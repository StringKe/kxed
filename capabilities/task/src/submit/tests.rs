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
    const IDENTITY: &'static str = "test.submit.unawaited";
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
    assert_eq!(field(&warnings[0], "task"), Some(Unawaited::IDENTITY));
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
