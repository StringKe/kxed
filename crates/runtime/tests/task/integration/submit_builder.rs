use kxed_core::plugin::AppState;
use kxed_core::testing::{PluginHarness, RunningPluginHarness, EVENT_LIMIT, UNTESTED_DEADLINE};
use kxed_core::{AppCtx, AppErr, Reject, StatusCode};
use kxed_runtime::task::{
    task, AppCtxTasks, NormalTask, RetryPolicy, TaskCtx, TaskLookupError, TaskOptionsError,
    TaskPlugin, TaskSettings, TaskStatus, TaskSubmitError,
};
use serde::{Deserialize, Serialize};
use std::sync::Mutex;
use std::time::{Duration, SystemTime};

#[derive(Serialize, Deserialize)]
struct SubmitDouble(u32);

#[task]
impl NormalTask for SubmitDouble {
    async fn run(self, _ctx: &TaskCtx) -> Result<u32, AppErr> {
        Ok(self.0 * 2)
    }
}

static DELIVERIES: Mutex<Vec<(String, String)>> = Mutex::new(Vec::new());

/// 第一次 attempt 以确定未执行的 503 失败，第二次成功；每次都记下自己看到的投递键。
#[derive(Serialize, Deserialize)]
struct SubmitFlaky(String);

#[task]
impl NormalTask for SubmitFlaky {
    async fn run(self, ctx: &TaskCtx) -> Result<(), AppErr> {
        let mut deliveries = DELIVERIES.lock().unwrap();
        let first = !deliveries.iter().any(|(label, _)| *label == self.0);
        deliveries.push((self.0, ctx.delivery_key().to_string()));
        if first {
            return Err(AppErr::from(Reject::Busy));
        }
        Ok(())
    }
}

async fn boot() -> RunningPluginHarness {
    PluginHarness::new()
        .plugin(TaskPlugin::new(TaskSettings::default()))
        .boot()
        .await
        .unwrap()
}

#[tokio::test]
async fn submit_runs_with_declared_defaults_and_chained_triggers() {
    let mut app = boot().await;
    let ctx = app.app().clone();
    let now = ctx.submit(SubmitDouble(21)).await.unwrap();
    assert_eq!(now.output().await.unwrap(), 42);
    let after = ctx
        .submit(SubmitDouble(5))
        .after(Duration::from_millis(1))
        .await
        .unwrap();
    let at = ctx
        .submit(SubmitDouble(7))
        .at(SystemTime::now())
        .priority(kxed_runtime::task::TaskPriority::High)
        .await
        .unwrap();
    assert_eq!(after.output().await.unwrap(), 10);
    assert_eq!(at.output().await.unwrap(), 14);
    assert_eq!(at.status().await.unwrap(), TaskStatus::Succeeded);
    app.shutdown().await.unwrap();
}

#[tokio::test]
async fn keys_are_validated_when_awaited_and_deduplicate_admissions() {
    let mut app = boot().await;
    let ctx = app.app().clone();
    let empty = ctx.submit(SubmitDouble(1)).key("").await.unwrap_err();
    assert_eq!(
        empty,
        TaskSubmitError::InvalidOptions(TaskOptionsError::EmptyIdempotencyKey)
    );
    let response = AppErr::from(empty);
    assert_eq!(response.status(), StatusCode::BAD_REQUEST);
    assert_eq!(response.code(), Some("task_invalid_idempotency_key"));
    let long = ctx.submit(SubmitDouble(1)).key("k".repeat(257)).await;
    assert_eq!(
        long.unwrap_err(),
        TaskSubmitError::InvalidOptions(TaskOptionsError::IdempotencyKeyTooLong)
    );

    let first = ctx.submit(SubmitDouble(2)).key("order-2").await.unwrap();
    let again = ctx.submit(SubmitDouble(2)).key("order-2").await.unwrap();
    assert_eq!(first.id(), again.id());
    app.shutdown().await.unwrap();
}

#[tokio::test]
async fn lookup_task_parses_the_text_id_and_rejects_malformed_ids() {
    let mut app = boot().await;
    let ctx = app.app().clone();
    let handle = ctx
        .submit(SubmitDouble(3))
        .after(UNTESTED_DEADLINE)
        .await
        .unwrap();
    let found = ctx
        .lookup_task::<SubmitDouble>(&handle.id().to_string())
        .await
        .unwrap();
    assert_eq!(found.id(), handle.id());
    assert_eq!(found.status().await.unwrap(), TaskStatus::Scheduled);

    let invalid = ctx.lookup_task::<SubmitDouble>("not-a-task-id").await;
    let invalid = invalid.unwrap_err();
    assert!(matches!(invalid, TaskLookupError::InvalidId(_)));
    let response = AppErr::from(invalid);
    assert_eq!(response.status(), StatusCode::BAD_REQUEST);
    assert_eq!(response.code(), Some("task_invalid_id"));
    handle.cancel().await.unwrap();
    app.shutdown().await.unwrap();
}

#[tokio::test]
async fn submit_without_a_task_plugin_is_closed() {
    let ctx = AppCtx::new(AppState::default());
    assert_eq!(
        ctx.submit(SubmitDouble(1)).await.unwrap_err(),
        TaskSubmitError::Closed
    );
}

#[tokio::test]
async fn delivery_key_is_stable_across_attempts_of_one_record() {
    let mut app = boot().await;
    let ctx = app.app().clone();
    let retry = RetryPolicy::fixed(2, Duration::ZERO).idempotent();
    let keyed = ctx
        .submit(SubmitFlaky("keyed".to_owned()))
        .retry(retry)
        .key("receipt-7")
        .await
        .unwrap();
    let derived = ctx
        .submit(SubmitFlaky("derived".to_owned()))
        .retry(retry)
        .await
        .unwrap();
    tokio::time::timeout(EVENT_LIMIT, async {
        keyed.output().await.unwrap();
        derived.output().await.unwrap();
    })
    .await
    .unwrap();

    let deliveries = DELIVERIES.lock().unwrap().clone();
    let keys = |label: &str| -> Vec<String> {
        deliveries
            .iter()
            .filter(|(seen, _)| seen == label)
            .map(|(_, key)| key.clone())
            .collect()
    };
    assert_eq!(keys("keyed"), ["receipt-7", "receipt-7"]);
    let derived_key = format!("task-{}", derived.id());
    assert_eq!(keys("derived"), [derived_key.clone(), derived_key]);
    app.shutdown().await.unwrap();
}
