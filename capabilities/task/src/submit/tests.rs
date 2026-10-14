//! 没有 `.await` 就丢弃的提交不会悄悄消失：写一条带 Task 名的 warn；轮询过的提交被丢弃时不写。

use crate::{AppCtxTasks as _, NormalTask, TaskCtx, TaskMode, TaskSpec, TaskSubmitError};
use kxed_core::plugin::AppState;
use kxed_core::AppCtx;
use serde::{Deserialize, Serialize};
use std::sync::{Arc, Mutex};
use tracing::field::{Field, Visit};
use tracing::span::{Attributes, Id, Record};
use tracing::{Event, Level, Metadata, Subscriber};

#[derive(Serialize, Deserialize)]
struct Unawaited;

impl TaskSpec for Unawaited {
    type Output = ();
    type Error = ();
    const KEY: u64 = 60_100;
    const NAME: &'static str = "test.submit.unawaited";
    const MODE: TaskMode = TaskMode::Normal;
    const MAX_ENCODED_INPUT_BYTES: usize = 64;
    const MAX_ENCODED_RESULT_BYTES: usize = 64;
}

impl NormalTask for Unawaited {
    async fn run(self, _context: &TaskCtx) -> Result<(), ()> {
        Ok(())
    }
}

type Warnings = Arc<Mutex<Vec<Vec<(String, String)>>>>;

/// 只记录 WARN 事件字段的 subscriber。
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

#[test]
fn a_submit_dropped_without_await_warns_with_the_task_name() {
    let warnings = Warnings::default();
    tracing::subscriber::with_default(Warns(warnings.clone()), || {
        kxed_core::testing::pin_callsite_interest();
        let app = AppCtx::new(AppState::default());
        drop(app.submit(Unawaited).key("order-7"));
    });
    let warnings = warnings.lock().unwrap();
    assert_eq!(warnings.len(), 1, "{warnings:?}");
    assert_eq!(field(&warnings[0], "task"), Some(Unawaited::NAME));
    assert!(
        field(&warnings[0], "message").is_some_and(|message| message.contains("not submitted")),
        "{warnings:?}"
    );
}

#[tokio::test]
async fn an_awaited_submit_does_not_warn() {
    let warnings = Warnings::default();
    let _guard = tracing::subscriber::set_default(Warns(warnings.clone()));
    kxed_core::testing::pin_callsite_interest();
    let app = AppCtx::new(AppState::default());
    let outcome = app.submit(Unawaited).key("order-8").await;
    assert!(
        matches!(outcome, Err(TaskSubmitError::Closed)),
        "no TaskService is installed"
    );
    assert!(warnings.lock().unwrap().is_empty(), "{warnings:?}");
}

/// 显式内存模式看不到其他进程在执行什么，互斥键在那里不接受而不是静默失效；键不合规在提交时报错。
#[tokio::test]
async fn exclusive_submissions_need_task_storage_and_a_valid_key() {
    use crate::storage::ExclusiveMode;
    use crate::{TaskOptionsError, TaskService, TaskSettings};

    let service = TaskService::new(TaskSettings::default()).unwrap();
    service.register_normal::<Unawaited>().unwrap();
    let submit = |key: &str, mode| service.submit(Unawaited).exclusive(key, mode);
    let refused = submit("account:1", ExclusiveMode::Queue).await;
    let needs_storage = TaskOptionsError::ExclusiveNeedsStorage;
    assert!(
        matches!(refused, Err(TaskSubmitError::InvalidOptions(error)) if error == needs_storage)
    );
    let invalid = submit("two words", ExclusiveMode::Skip).await;
    let invalid_key = TaskOptionsError::InvalidExclusiveKey;
    assert!(matches!(invalid, Err(TaskSubmitError::InvalidOptions(error)) if error == invalid_key));
    assert!(service.submit(Unawaited).await.is_ok());
    service.shutdown().await.unwrap();
}

/// `.then`、`.catch` 与 failed 钩子随前一条的终态一起写进存储，显式内存模式没有这一步：提交与注册时直接拒绝。
#[tokio::test]
async fn chains_and_failed_hooks_need_task_storage() {
    use crate::{TaskFailure, TaskOptionsError, TaskRegistrationError, TaskService, TaskSettings};

    #[derive(Serialize, Deserialize)]
    struct Hooked;

    impl TaskSpec for Hooked {
        type Output = ();
        type Error = ();
        const KEY: u64 = 60_102;
        const NAME: &'static str = "test.submit.hooked";
        const MODE: TaskMode = TaskMode::Normal;
        const MAX_ENCODED_INPUT_BYTES: usize = 64;
        const MAX_ENCODED_RESULT_BYTES: usize = 64;
        const FAILED_HOOK: bool = true;
    }

    impl NormalTask for Hooked {
        async fn run(self, _context: &TaskCtx) -> Result<(), ()> {
            Ok(())
        }

        async fn failed(self, _context: &TaskCtx, _failure: TaskFailure<()>) {}
    }

    let service = TaskService::new(TaskSettings::default()).unwrap();
    let refused = TaskRegistrationError::FailedHookRequiresDurable { key: Hooked::KEY };
    assert_eq!(service.register_normal::<Hooked>(), Err(refused));
    service.register_normal::<Unawaited>().unwrap();
    let needs_storage = TaskOptionsError::ChainNeedsStorage;
    let chained = service.submit(Unawaited).then(Unawaited).await;
    assert!(
        matches!(chained, Err(TaskSubmitError::InvalidOptions(error)) if error == needs_storage)
    );
    let caught = service.submit(Unawaited).catch(Unawaited).await;
    assert!(
        matches!(caught, Err(TaskSubmitError::InvalidOptions(error)) if error == needs_storage)
    );
    service.shutdown().await.unwrap();
}

/// 唯一键、限速与全局并发都经共用的 Task 存储判定，显式内存模式在提交与注册时拒绝；键不合规或同时带取消令牌在提交时报错，限额越界在注册时报错。
#[tokio::test]
async fn unique_keys_and_limits_need_task_storage() {
    use crate::{CancellationToken, TaskOptionsError, TaskRate, TaskRegistrationError};
    use crate::{TaskService, TaskSettings};
    use std::time::Duration;

    #[derive(Serialize, Deserialize)]
    struct Limited;

    impl TaskSpec for Limited {
        type Output = ();
        type Error = ();
        const KEY: u64 = 60_103;
        const NAME: &'static str = "test.submit.limited";
        const MODE: TaskMode = TaskMode::Normal;
        const MAX_ENCODED_INPUT_BYTES: usize = 64;
        const MAX_ENCODED_RESULT_BYTES: usize = 64;
        const RATE: Option<TaskRate> = Some(TaskRate::new(0, Duration::from_secs(1)));
        const GLOBAL_CONCURRENCY: Option<u32> = Some(2);
    }

    impl NormalTask for Limited {
        async fn run(self, _context: &TaskCtx) -> Result<(), ()> {
            Ok(())
        }
    }

    let service = TaskService::new(TaskSettings::default()).unwrap();
    let refused = TaskRegistrationError::LimitRequiresDurable { key: Limited::KEY };
    assert_eq!(service.register_normal::<Limited>(), Err(refused));
    let invalid = TaskRegistrationError::InvalidLimit { key: Limited::KEY };
    let registry = crate::registry::Registry::default();
    assert_eq!(registry.register_normal::<Limited>(), Err(invalid));
    service.register_normal::<Unawaited>().unwrap();
    let options = |outcome: Result<_, TaskSubmitError>| match outcome {
        Err(TaskSubmitError::InvalidOptions(error)) => Some(error),
        _ => None,
    };
    let unique = |key: &str| service.submit(Unawaited).unique_until_started(key);
    let needs_storage = Some(TaskOptionsError::UniqueNeedsStorage);
    assert_eq!(options(unique("order:1").await), needs_storage);
    let empty = Some(TaskOptionsError::InvalidUniqueKey);
    assert_eq!(options(unique("").await), empty);
    let linked = unique("order:1")
        .cancellation(CancellationToken::new())
        .await;
    assert_eq!(
        options(linked),
        Some(TaskOptionsError::UniqueLinkedCancellation)
    );
    service.shutdown().await.unwrap();
}

/// 提交处的 `.unique` 挡到结束，`.unique_until_started` 挡到开始执行，后写的覆盖先写的。
#[tokio::test]
async fn the_submit_site_names_the_unique_stage_with_the_method() {
    use crate::{TaskService, TaskSettings, UniquePolicy};
    let service = TaskService::new(TaskSettings::default()).unwrap();
    let mut finished = service.submit(Unawaited).unique("order:1");
    let started = service.submit(Unawaited).unique("order:1");
    let mut started = started.unique_until_started("order:2");
    let finished = finished.unique.take();
    assert_eq!(
        finished,
        Some(("order:1".into(), UniquePolicy::UntilFinished))
    );
    let started = started.unique.take();
    assert_eq!(
        started,
        Some(("order:2".into(), UniquePolicy::UntilStarted))
    );
    service.shutdown().await.unwrap();
}

/// 声明里的唯一键与互斥键同死信、限额一样在注册时拒绝，而不是等到第一次提交才返回 500。
#[tokio::test]
async fn declared_unique_and_exclusive_keys_are_refused_at_registration() {
    use crate::{TaskRegistrationError, TaskService, TaskSettings};

    #[derive(Serialize, Deserialize)]
    struct Declared;

    impl TaskSpec for Declared {
        type Output = ();
        type Error = ();
        const KEY: u64 = 60_104;
        const NAME: &'static str = "test.submit.declared";
        const MODE: TaskMode = TaskMode::Normal;
        const MAX_ENCODED_INPUT_BYTES: usize = 64;
        const MAX_ENCODED_RESULT_BYTES: usize = 64;
        const UNIQUE: bool = true;
        const EXCLUSIVE: bool = true;
    }

    impl NormalTask for Declared {
        async fn run(self, _context: &TaskCtx) -> Result<(), ()> {
            Ok(())
        }
    }

    let service = TaskService::new(TaskSettings::default()).unwrap();
    let refused = TaskRegistrationError::UniqueRequiresDurable { key: Declared::KEY };
    assert_eq!(service.register_normal::<Declared>(), Err(refused));
    assert_eq!(Declared::storage_refusal(), Some(refused));
    service.shutdown().await.unwrap();
}

/// 记录器拿到的是提交时生效的选项：优先级、定时时刻与幂等键如实记录，没写的选项取声明的缺省。
#[cfg(feature = "testing")]
#[tokio::test]
async fn the_recorder_sees_the_options_of_each_admitted_submission() {
    use crate::testing::{record_submissions, SubmissionRecorder, Submitted};
    use crate::{TaskPriority, TaskService, TaskSettings};
    use kxed_core::testing::UNTESTED_LEASE;

    #[derive(Serialize, Deserialize)]
    struct Recorded;

    impl TaskSpec for Recorded {
        type Output = ();
        type Error = ();
        const KEY: u64 = 60_101;
        const NAME: &'static str = "test.submit.recorded";
        const MODE: TaskMode = TaskMode::Normal;
        const MAX_ENCODED_INPUT_BYTES: usize = 64;
        const MAX_ENCODED_RESULT_BYTES: usize = 64;
    }

    impl NormalTask for Recorded {
        async fn run(self, _context: &TaskCtx) -> Result<(), ()> {
            Ok(())
        }
    }

    let seen: Arc<Mutex<Vec<Submitted>>> = Arc::default();
    let sink = seen.clone();
    let recorder: SubmissionRecorder = Arc::new(move |submitted: &Submitted| {
        if submitted.name == Recorded::NAME {
            sink.lock().unwrap().push(submitted.clone());
        }
    });
    record_submissions(Some(recorder));
    let service = TaskService::new(TaskSettings::default()).unwrap();
    service.register_normal::<Recorded>().unwrap();
    let scheduled = service
        .submit(Recorded)
        .priority(TaskPriority::High)
        .key("order-9")
        .after(UNTESTED_LEASE);
    let scheduled = scheduled.await.unwrap();
    service.submit(Recorded).await.unwrap();
    record_submissions(None);
    let seen = seen.lock().unwrap().clone();
    assert_eq!(seen.len(), 2, "{seen:?}");
    let (later, now) = (&seen[0], &seen[1]);
    assert_eq!(later.priority, TaskPriority::High);
    assert_eq!(later.key.as_deref(), Some("order-9"));
    assert!(later
        .run_at
        .is_some_and(|at| at > std::time::SystemTime::now()));
    assert!(later.deadline.is_none() && later.exclusive.is_none());
    assert!(later.decode::<Recorded>().is_some());
    assert_eq!(now.priority, TaskPriority::Normal);
    assert_eq!((now.run_at, now.key.as_deref()), (None, None));
    scheduled.cancel().await.unwrap();
    service.shutdown().await.unwrap();
}
