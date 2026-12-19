use super::super::definition::{FlowDefinition, StepFailure};
use super::super::model::{RunStatus, StepEffect, StepStatus};
use super::super::runner::Flow;
use super::{TestClock, LEASE, RETRY_DELAY};
use crate::state_machine::{SqlStateMachineStore, StateMachineHandle};
use serde_json::json;
use std::sync::atomic::{AtomicUsize, Ordering};
use std::sync::Arc;
use std::time::Duration;

fn definition(fail_first: Arc<AtomicUsize>) -> FlowDefinition {
    FlowDefinition::builder("restart")
        .step("snapshot", StepEffect::ReadOnly, |_| {
            Box::pin(async move {
                Ok(super::super::definition::StepDone::new(
                    json!({ "sha": "abc" }),
                ))
            })
        })
        .step("upload", StepEffect::ExternalWrite, move |_| {
            let fail_first = Arc::clone(&fail_first);
            Box::pin(async move {
                if fail_first.fetch_add(1, Ordering::SeqCst) == 0 {
                    return Err(StepFailure::new("upload failed before restart"));
                }
                Ok(super::super::definition::StepDone::new(
                    json!({ "ok": true }),
                ))
            })
        })
        .retry_delay(RETRY_DELAY)
        .lease(LEASE)
        .build()
        .unwrap()
}

async fn open(path: &std::path::Path) -> StateMachineHandle {
    let db = sea_orm::Database::connect(format!("sqlite://{}?mode=rwc", path.display()))
        .await
        .unwrap();
    SqlStateMachineStore::migrate(&db).await.unwrap();
    StateMachineHandle::with_sql(
        SqlStateMachineStore::new(db).unwrap(),
        Duration::from_secs(5),
    )
}

#[tokio::test]
async fn failed_run_survives_restart_and_resumes_from_failed_step() {
    let dir = tempfile::tempdir().unwrap();
    let path = dir.path().join("flow.sqlite");
    let clock = TestClock::new();
    let fail_first = Arc::new(AtomicUsize::new(0));
    let calls = Arc::clone(&fail_first);

    let first = Flow::with_clock(
        &open(&path).await,
        definition(Arc::clone(&calls)),
        clock.reader(),
    )
    .unwrap();
    first
        .create("restart-1", json!({ "commit": "abc" }))
        .await
        .unwrap();
    let stopped = first.run("restart-1").await.unwrap();
    assert_eq!(stopped.status, RunStatus::Failed);
    assert_eq!(stopped.steps[1].status, StepStatus::Failed);
    drop(first);

    let second = Flow::with_clock(&open(&path).await, definition(calls), clock.reader()).unwrap();
    let reloaded = second.status("restart-1").await.unwrap().unwrap();
    assert_eq!(reloaded.status, RunStatus::Failed);
    assert_eq!(reloaded.steps[0].status, StepStatus::Succeeded);
    assert_eq!(reloaded.steps[0].output, json!({ "sha": "abc" }));
    assert_eq!(
        reloaded.steps[1].error.as_deref(),
        Some("upload failed before restart")
    );
    assert_eq!(reloaded.steps[1].attempts, 1);

    let resumed = second.resume("restart-1", "alice").await.unwrap();
    assert_eq!(resumed.status, RunStatus::Succeeded);
    assert_eq!(resumed.steps[0].attempts, 1);
    assert_eq!(resumed.steps[1].attempts, 2);
    assert_eq!(fail_first.load(Ordering::SeqCst), 2);
}
