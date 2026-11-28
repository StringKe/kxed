//! 慢 attempt 日志：`#[task(slow = ..)]` 覆盖 `tasks.slow_threshold`，`0s` 对该声明关闭；每个声明名每个窗口一条。

use super::tests::{admitted_as, shared_with};
use super::*;
use crate::task::{RetryPolicy, TaskSettings, TaskSpec, TaskStatus};
use std::sync::Mutex;
use tracing::field::{Field, Visit};
use tracing::span::{Attributes, Id, Record};
use tracing::{Event, Level, Metadata, Subscriber};

const GLOBAL: Duration = Duration::from_millis(10);
const RAN: Duration = Duration::from_millis(50);

type Warnings = Arc<Mutex<Vec<Vec<(String, String)>>>>;

struct Warns(Warnings);

struct Fields<'a>(&'a mut Vec<(String, String)>);

impl Visit for Fields<'_> {
    fn record_debug(&mut self, field: &Field, value: &dyn std::fmt::Debug) {
        self.0.push((field.name().to_owned(), format!("{value:?}")));
    }

    fn record_str(&mut self, field: &Field, value: &str) {
        self.0.push((field.name().to_owned(), value.to_owned()));
    }
}

impl Subscriber for Warns {
    fn enabled(&self, metadata: &Metadata<'_>) -> bool {
        *metadata.level() == Level::WARN
    }

    fn new_span(&self, _: &Attributes<'_>) -> Id {
        Id::from_u64(1)
    }

    fn record(&self, _: &Id, _: &Record<'_>) {}

    fn record_follows_from(&self, _: &Id, _: &Id) {}

    fn event(&self, event: &Event<'_>) {
        let mut fields = Vec::new();
        event.record(&mut Fields(&mut fields));
        self.0.lock().unwrap().push(fields);
    }

    fn enter(&self, _: &Id) {}

    fn exit(&self, _: &Id) {}
}

fn field<'a>(fields: &'a [(String, String)], name: &str) -> Option<&'a str> {
    fields
        .iter()
        .find(|(key, _)| key == name)
        .map(|(_, value)| value.as_str())
}

macro_rules! probe {
    ($name:ident, $key:literal, $slow:expr) => {
        #[derive(serde::Serialize, serde::Deserialize)]
        struct $name;

        impl TaskSpec for $name {
            type Output = ();
            type Error = ();
            const KEY: u64 = $key;
            const NAME: &'static str = concat!("test.slow.", stringify!($name));
            const MODE: crate::task::TaskMode = crate::task::TaskMode::Normal;
            const MAX_ENCODED_INPUT_BYTES: usize = 64;
            const MAX_ENCODED_RESULT_BYTES: usize = 64;
            const SLOW_THRESHOLD: Option<Duration> = $slow;
        }

        impl crate::task::NormalTask for $name {
            async fn run(self, _context: &TaskCtx) -> Result<(), ()> {
                Ok(())
            }
        }
    };
}

probe!(Inherits, 45_201, None);
probe!(TurnedOff, 45_202, Some(Duration::ZERO));
probe!(Lenient, 45_203, Some(Duration::from_secs(1)));
probe!(Strict, 45_204, Some(Duration::from_millis(5)));

/// 以 `global` 为 `tasks.slow_threshold` 结算一次运行了 `RAN` 的成功 attempt，返回期间写下的 warn。
async fn settle<T: crate::task::NormalTask>(
    global: Duration,
    times: usize,
) -> Vec<Vec<(String, String)>> {
    let warnings = Warnings::default();
    let _guard = tracing::subscriber::set_default(Warns(warnings.clone()));
    kxed_core::testing::pin_callsite_interest();
    let settings = TaskSettings {
        slow_threshold: global,
        ..TaskSettings::default()
    };
    let shared = shared_with(settings);
    for _ in 0..times {
        let (entry, work) = admitted_as::<T>(&shared, RetryPolicy::none()).await;
        let done = WorkerDone {
            entry: entry.clone(),
            work,
            result: WorkerResult::Execution(Execution::Success(bytes::Bytes::new())),
            ran: Some(RAN),
        };
        finish_worker(&shared, done);
        assert_eq!(entry.status(), TaskStatus::Succeeded);
    }
    shared.expire_all();
    let warnings = warnings.lock().unwrap().clone();
    warnings
}

#[tokio::test]
async fn slow_threshold_from_config_applies_when_the_declaration_is_silent() {
    let warnings = settle::<Inherits>(GLOBAL, 2).await;
    assert_eq!(
        warnings.len(),
        1,
        "one warning per declaration and window: {warnings:?}"
    );
    let warning = &warnings[0];
    assert_eq!(field(warning, "task"), Some(Inherits::NAME));
    assert_eq!(field(warning, "attempt"), Some("0"));
    assert_eq!(field(warning, "elapsed_ms"), Some("50"));
    assert_eq!(field(warning, "threshold_ms"), Some("10"));
    assert!(
        field(warning, "task_id").is_some_and(|id| id.len() == 32),
        "{warning:?}"
    );
}

#[tokio::test]
async fn slow_threshold_declared_on_the_task_overrides_the_config() {
    assert!(
        settle::<TurnedOff>(GLOBAL, 1).await.is_empty(),
        "0s turns it off"
    );
    assert!(
        settle::<Lenient>(GLOBAL, 1).await.is_empty(),
        "1s is not exceeded"
    );
    let strict = settle::<Strict>(Duration::ZERO, 1).await;
    assert_eq!(
        strict.len(),
        1,
        "applies even with the config off: {strict:?}"
    );
    assert_eq!(field(&strict[0], "threshold_ms"), Some("5"));
}

#[tokio::test]
async fn slow_threshold_off_in_config_writes_nothing() {
    assert!(settle::<Inherits>(Duration::ZERO, 1).await.is_empty());
}
