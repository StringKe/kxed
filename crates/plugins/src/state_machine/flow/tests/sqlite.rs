use super::super::definition::{FlowDefinition, StepFailure};
use super::super::model::{RunStatus, StepEffect, StepStatus};
use super::super::runner::Flow;
use super::{LEASE, RETRY_DELAY, TestClock};
use crate::state_machine::{SqlStateMachineStore, StateMachineHandle};
use serde_json::json;
use std::sync::Arc;
use std::sync::atomic::{AtomicUsize, Ordering};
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

#[tokio::test]
async fn upgraded_external_write_step_does_not_replay_after_sqlite_takeover() {
    use super::super::error::FlowError;
    use tokio::sync::Notify;

    for old_effect in [
        StepEffect::ExternalWrite,
        StepEffect::ReadOnly,
        StepEffect::Idempotent,
    ] {
        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join("runs.sqlite");
        let log = dir.path().join("receipts.txt");
        let clock = TestClock::new();

        let initial = FlowDefinition::builder("report")
            .step("publish", old_effect, |_| {
                Box::pin(async { Ok(super::super::definition::StepDone::new(json!(0))) })
            })
            .lease(LEASE)
            .retry_delay(RETRY_DELAY)
            .build()
            .unwrap();
        Flow::with_clock(&open(&path).await, initial, clock.reader())
            .unwrap()
            .create("r1", json!({}))
            .await
            .unwrap();

        let ready = Arc::new(Notify::new());
        let sig = Arc::clone(&ready);
        let out = log.clone();
        let upgraded = FlowDefinition::builder("report")
            .step("publish", StepEffect::ExternalWrite, move |_| {
                let sig = Arc::clone(&sig);
                let out = out.clone();
                Box::pin(async move {
                    let prior = std::fs::read_to_string(&out).unwrap_or_default();
                    std::fs::write(&out, format!("{prior}x")).unwrap();
                    if prior.is_empty() {
                        sig.notify_one();
                        std::future::pending::<()>().await;
                    }
                    Ok(super::super::definition::StepDone::new(json!(1)))
                })
            })
            .lease(LEASE)
            .retry_delay(RETRY_DELAY)
            .build()
            .unwrap();

        let first = Flow::with_clock(&open(&path).await, upgraded.clone(), clock.reader()).unwrap();
        let task = tokio::spawn(async move { first.run("r1").await });
        ready.notified().await;
        task.abort();
        let _ = task.await;

        let other = Flow::with_clock(&open(&path).await, upgraded, clock.reader()).unwrap();
        let before = other.status("r1").await.unwrap().unwrap();
        assert_eq!(before.steps[0].status, StepStatus::Running);
        assert_eq!(before.steps[0].effect, StepEffect::ExternalWrite);
        assert!(matches!(other.run("r1").await, Err(FlowError::Busy { .. })));

        clock.advance(LEASE.as_millis() as i64 + 1);
        let downgraded = FlowDefinition::builder("report")
            .step("publish", StepEffect::ReadOnly, move |_| {
                let out = log.clone();
                Box::pin(async move {
                    let prior = std::fs::read_to_string(&out).unwrap_or_default();
                    std::fs::write(&out, format!("{prior}x")).unwrap();
                    Ok(super::super::definition::StepDone::new(json!(2)))
                })
            })
            .lease(LEASE)
            .retry_delay(RETRY_DELAY)
            .build()
            .unwrap();
        let after = Flow::with_clock(&open(&path).await, downgraded, clock.reader())
            .unwrap()
            .run("r1")
            .await
            .unwrap();
        assert_eq!(after.status, RunStatus::Failed);
        assert_eq!(after.steps[0].status, StepStatus::Failed);
        assert_eq!(after.steps[0].attempts, 1);
        assert_eq!(
            std::fs::read(dir.path().join("receipts.txt"))
                .unwrap()
                .len(),
            1
        );
    }
}
