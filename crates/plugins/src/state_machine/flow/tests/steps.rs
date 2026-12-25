use super::super::definition::{FlowDefinition, StepDone, StepFailure};
use super::super::error::FlowError;
use super::super::model::{RunStatus, StepEffect, StepStatus};
use super::{LEASE, RETRY_DELAY, TestClock, flow, ok};
use serde_json::json;
use std::sync::Arc;
use std::sync::atomic::{AtomicUsize, Ordering};

#[tokio::test]
async fn run_persists_every_step_and_does_not_repeat_finished_runs() {
    let clock = TestClock::new();
    let hits = Arc::new(AtomicUsize::new(0));
    let h = Arc::clone(&hits);
    let definition = FlowDefinition::builder("release")
        .step("snapshot", StepEffect::ReadOnly, move |ctx| {
            let h = Arc::clone(&h);
            Box::pin(async move {
                h.fetch_add(1, Ordering::SeqCst);
                let commit = ctx.input["commit"].clone();
                let sha = commit.as_str().unwrap_or_default().to_uppercase();
                Ok(StepDone::new(json!({ "sha": sha })).with_input(json!({ "commit": commit })))
            })
        })
        .step("build", StepEffect::ExternalWrite, |ctx| {
            Box::pin(async move {
                let sha = ctx.output("snapshot").unwrap()["sha"].as_str().unwrap();
                ok(json!({ "artifact": format!("build-{sha}") }))
            })
        })
        .retry_delay(RETRY_DELAY)
        .lease(LEASE)
        .build()
        .unwrap();
    let flow = flow(definition, &clock);

    let created = flow
        .create("rel-1", json!({ "commit": "abc" }))
        .await
        .unwrap();
    assert_eq!(created.status, RunStatus::Pending);
    assert_eq!(created.steps.len(), 2);
    assert!(
        created
            .steps
            .iter()
            .all(|step| step.status == StepStatus::Pending)
    );
    assert_eq!(created.steps[1].effect, StepEffect::ExternalWrite);

    let done = flow.run("rel-1").await.unwrap();
    assert_eq!(done.status, RunStatus::Succeeded);
    assert_eq!(done.steps[0].status, StepStatus::Succeeded);
    assert_eq!(done.steps[0].input, json!({ "commit": "abc" }));
    assert_eq!(done.steps[0].output, json!({ "sha": "ABC" }));
    assert_eq!(done.steps[1].output, json!({ "artifact": "build-ABC" }));
    assert!(
        done.steps
            .iter()
            .all(|step| step.attempts == 1 && step.finished_at_unix_ms.is_some())
    );
    assert!(done.lease_owner.is_none());
    assert_eq!(hits.load(Ordering::SeqCst), 1);

    let again = flow.run("rel-1").await.unwrap();
    assert_eq!(again.status, RunStatus::Succeeded);
    assert_eq!(hits.load(Ordering::SeqCst), 1);

    let history = flow.history("rel-1", 20).await.unwrap();
    assert_eq!(history[0].to_state, "succeeded");
    assert!(history.iter().any(|entry| entry.event == "claim"));
}

#[tokio::test]
async fn external_write_failure_stops_and_resume_continues_from_failed_step() {
    let clock = TestClock::new();
    let snapshots = Arc::new(AtomicUsize::new(0));
    let uploads = Arc::new(AtomicUsize::new(0));
    let writes = Arc::new(AtomicUsize::new(0));
    let s = Arc::clone(&snapshots);
    let u = Arc::clone(&uploads);
    let w = Arc::clone(&writes);
    let definition = FlowDefinition::builder("release")
        .step("snapshot", StepEffect::ReadOnly, move |_| {
            let s = Arc::clone(&s);
            Box::pin(async move {
                s.fetch_add(1, Ordering::SeqCst);
                ok(json!({ "locked": true }))
            })
        })
        .step("upload", StepEffect::ExternalWrite, move |_| {
            let u = Arc::clone(&u);
            Box::pin(async move {
                let call = u.fetch_add(1, Ordering::SeqCst) + 1;
                if call == 1 {
                    return Err(StepFailure::new("object store returned 503"));
                }
                ok(json!({ "uploaded": call }))
            })
        })
        .step("dns", StepEffect::ExternalWrite, move |_| {
            let w = Arc::clone(&w);
            Box::pin(async move {
                w.fetch_add(1, Ordering::SeqCst);
                ok(json!({ "dns": "updated" }))
            })
        })
        .retry_delay(RETRY_DELAY)
        .lease(LEASE)
        .build()
        .unwrap();
    let flow = flow(definition, &clock);
    flow.create("rel-2", json!({})).await.unwrap();

    let stopped = flow.run("rel-2").await.unwrap();
    assert_eq!(stopped.status, RunStatus::Failed);
    assert_eq!(stopped.steps[0].status, StepStatus::Succeeded);
    assert_eq!(stopped.steps[1].status, StepStatus::Failed);
    assert_eq!(stopped.steps[1].attempts, 1);
    assert_eq!(
        stopped.steps[1].error.as_deref(),
        Some("object store returned 503")
    );
    assert_eq!(stopped.steps[2].status, StepStatus::Pending);
    assert_eq!(
        uploads.load(Ordering::SeqCst),
        1,
        "external write must not retry"
    );
    assert_eq!(writes.load(Ordering::SeqCst), 0);
    assert_eq!(
        stopped.current_step().map(|step| step.step.as_str()),
        Some("upload")
    );

    let blocked = flow.run("rel-2").await.unwrap_err();
    assert!(matches!(blocked, FlowError::NeedsResume { .. }));

    let resumed = flow.resume("rel-2", "alice").await.unwrap();
    assert_eq!(resumed.status, RunStatus::Succeeded);
    assert_eq!(
        snapshots.load(Ordering::SeqCst),
        1,
        "finished step must not rerun"
    );
    assert_eq!(uploads.load(Ordering::SeqCst), 2);
    assert_eq!(writes.load(Ordering::SeqCst), 1);
    assert_eq!(resumed.steps[1].attempts, 2);
    assert_eq!(resumed.steps[1].budget_used, 0);
    assert!(resumed.steps[1].error.is_none());
    assert!(resumed.error.is_none());

    let history = flow.history("rel-2", 50).await.unwrap();
    let resume = history
        .iter()
        .find(|entry| entry.event == "resume")
        .unwrap();
    assert_eq!(resume.actor.as_deref(), Some("alice"));
    assert_eq!(resume.from_state, "failed");
    assert_eq!(resume.to_state, "running");
}

#[tokio::test]
async fn read_only_and_idempotent_steps_retry_within_budget() {
    let clock = TestClock::new();
    let flaky = Arc::new(AtomicUsize::new(0));
    let f = Arc::clone(&flaky);
    let definition = FlowDefinition::builder("retry")
        .step("check", StepEffect::ReadOnly, move |_| {
            let f = Arc::clone(&f);
            Box::pin(async move {
                let call = f.fetch_add(1, Ordering::SeqCst) + 1;
                if call < 3 {
                    return Err(StepFailure::new("certificate still pending"));
                }
                ok(json!({ "ready": true }))
            })
        })
        .max_attempts(3)
        .step("always-fails", StepEffect::Idempotent, |_| {
            Box::pin(async move { Err(StepFailure::new("still broken")) })
        })
        .max_attempts(2)
        .retry_delay(RETRY_DELAY)
        .lease(LEASE)
        .build()
        .unwrap();
    let flow = flow(definition, &clock);
    flow.create("r-1", json!({})).await.unwrap();

    let snapshot = flow.run("r-1").await.unwrap();
    assert_eq!(snapshot.steps[0].status, StepStatus::Succeeded);
    assert_eq!(snapshot.steps[0].attempts, 3);
    assert_eq!(snapshot.steps[1].status, StepStatus::Failed);
    assert_eq!(snapshot.steps[1].attempts, 2);
    assert_eq!(snapshot.status, RunStatus::Failed);

    let resumed = flow.resume("r-1", "bob").await.unwrap();
    assert_eq!(resumed.steps[1].attempts, 4);
    assert_eq!(resumed.status, RunStatus::Failed);
    assert_eq!(resumed.steps[0].attempts, 3);
}

#[tokio::test]
async fn resume_and_cancel_validate_state_and_actor() {
    let clock = TestClock::new();
    let definition = FlowDefinition::builder("guard")
        .step("one", StepEffect::ReadOnly, |_| {
            Box::pin(async { ok(json!({})) })
        })
        .retry_delay(RETRY_DELAY)
        .lease(LEASE)
        .build()
        .unwrap();
    let flow = flow(definition, &clock);
    flow.create("g-1", json!({})).await.unwrap();

    assert!(matches!(
        flow.resume("g-1", "alice").await.unwrap_err(),
        FlowError::InvalidState { .. }
    ));
    assert!(matches!(
        flow.resume("g-1", "  ").await.unwrap_err(),
        FlowError::ActorRequired
    ));
    assert!(matches!(
        flow.cancel("g-1", "").await.unwrap_err(),
        FlowError::ActorRequired
    ));
    assert!(matches!(
        flow.run("missing").await.unwrap_err(),
        FlowError::NotFound { .. }
    ));

    let cancelled = flow.cancel("g-1", "ops").await.unwrap();
    assert_eq!(cancelled.status, RunStatus::Cancelled);
    assert_eq!(cancelled.steps[0].status, StepStatus::Pending);
    assert_eq!(
        flow.cancel("g-1", "ops").await.unwrap().status,
        RunStatus::Cancelled
    );
    assert_eq!(flow.run("g-1").await.unwrap().status, RunStatus::Cancelled);
    assert!(matches!(
        flow.resume("g-1", "ops").await.unwrap_err(),
        FlowError::InvalidState { .. }
    ));

    let dup = flow.create("g-1", json!({})).await.unwrap();
    assert_eq!(dup.status, RunStatus::Cancelled);
}
