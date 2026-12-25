use super::super::definition::FlowDefinition;
use super::super::error::FlowError;
use super::super::model::{FlowEvent, Lease, RunStatus, StepEffect, StepStatus};
use super::super::runner::Flow;
use super::{LEASE, RETRY_DELAY, SHORT_LEASE, SLOW_STEP, TestClock, flow, flow_on, handle, ok};
use serde_json::json;
use std::sync::Arc;
use std::sync::atomic::{AtomicUsize, Ordering};

#[tokio::test]
async fn only_one_executor_can_drive_a_run() {
    let clock = TestClock::new();
    let entered = Arc::new(tokio::sync::Notify::new());
    let release = Arc::new(tokio::sync::Notify::new());
    let hits = Arc::new(AtomicUsize::new(0));
    let (e, r, h) = (
        Arc::clone(&entered),
        Arc::clone(&release),
        Arc::clone(&hits),
    );
    let definition = FlowDefinition::builder("single")
        .step("deploy", StepEffect::ExternalWrite, move |_| {
            let (e, r, h) = (Arc::clone(&e), Arc::clone(&r), Arc::clone(&h));
            Box::pin(async move {
                h.fetch_add(1, Ordering::SeqCst);
                e.notify_one();
                r.notified().await;
                ok(json!({ "switched": true }))
            })
        })
        .retry_delay(RETRY_DELAY)
        .lease(LEASE)
        .build()
        .unwrap();
    let handle = handle();
    let first = flow_on(&handle, definition.clone(), &clock);
    let second = flow_on(&handle, definition, &clock);
    first.create("s-1", json!({})).await.unwrap();

    let driver = tokio::spawn({
        let first = first.clone();
        async move { first.run("s-1").await }
    });
    entered.notified().await;

    let busy = second.run("s-1").await.unwrap_err();
    assert!(matches!(busy, FlowError::Busy { .. }));
    let running = second.status("s-1").await.unwrap().unwrap();
    assert_eq!(running.status, RunStatus::Running);
    assert!(running.lease_owner.is_some());

    release.notify_one();
    let done = driver.await.unwrap().unwrap();
    assert_eq!(done.status, RunStatus::Succeeded);
    assert_eq!(hits.load(Ordering::SeqCst), 1);
}

#[tokio::test]
async fn crashed_write_step_waits_for_confirmation_and_idempotent_step_takes_over() {
    let clock = TestClock::new();
    let writes = Arc::new(AtomicUsize::new(0));
    let w = Arc::clone(&writes);
    let definition = FlowDefinition::builder("crash")
        .step("switch", StepEffect::ExternalWrite, move |_| {
            let w = Arc::clone(&w);
            Box::pin(async move {
                let call = w.fetch_add(1, Ordering::SeqCst) + 1;
                if call == 1 {
                    std::future::pending::<()>().await;
                }
                ok(json!({ "switched": call }))
            })
        })
        .retry_delay(RETRY_DELAY)
        .lease(LEASE)
        .build()
        .unwrap();
    let runner = flow(definition, &clock);
    runner.create("c-1", json!({})).await.unwrap();

    let crashed = tokio::spawn({
        let runner = runner.clone();
        async move { runner.run("c-1").await }
    });
    while writes.load(Ordering::SeqCst) == 0 {
        tokio::task::yield_now().await;
    }
    crashed.abort();
    let _ = crashed.await;
    let stuck = runner.status("c-1").await.unwrap().unwrap();
    assert_eq!(stuck.status, RunStatus::Running);
    assert_eq!(stuck.steps[0].status, StepStatus::Running);

    let busy = runner.run("c-1").await.unwrap_err();
    assert!(
        matches!(busy, FlowError::Busy { .. }),
        "live lease still blocks takeover"
    );

    clock.advance(LEASE.as_millis() as i64 + 1);
    let expired = runner.run("c-1").await.unwrap();
    assert_eq!(expired.status, RunStatus::Failed);
    assert_eq!(expired.steps[0].status, StepStatus::Failed);
    assert_eq!(expired.steps[0].attempts, 1);
    assert!(
        expired.steps[0]
            .error
            .as_deref()
            .unwrap()
            .contains("outcome unknown")
    );
    assert_eq!(
        writes.load(Ordering::SeqCst),
        1,
        "write step is not replayed automatically"
    );

    let resumed = runner.resume("c-1", "alice").await.unwrap();
    assert_eq!(resumed.status, RunStatus::Succeeded);
    assert_eq!(resumed.steps[0].attempts, 2);
    assert_eq!(writes.load(Ordering::SeqCst), 2);

    let idem = FlowDefinition::builder("crash-idem")
        .step("upload", StepEffect::Idempotent, |_| {
            Box::pin(async { ok(json!({ "ok": true })) })
        })
        .retry_delay(RETRY_DELAY)
        .lease(LEASE)
        .build()
        .unwrap();
    let idem_flow = flow(idem, &clock);
    idem_flow.create("i-1", json!({})).await.unwrap();
    let stuck = mark_running(&idem_flow, "i-1").await;
    assert_eq!(stuck.steps[0].status, StepStatus::Running);
    clock.advance(LEASE.as_millis() as i64 + 1);
    let taken = idem_flow.run("i-1").await.unwrap();
    assert_eq!(taken.status, RunStatus::Succeeded);
    assert_eq!(taken.steps[0].attempts, 2);
}

async fn mark_running(flow: &Flow, run_id: &str) -> super::super::model::FlowSnapshot {
    let rec = flow.load(run_id).await.unwrap();
    let mut data = rec.data.clone();
    let owner = "crashed-executor".to_string();
    data.lease = Some(Lease {
        owner: owner.clone(),
        until_unix_ms: 1_000_000 + 30_000,
    });
    data.steps[0].status = StepStatus::Running;
    data.steps[0].attempts = 1;
    flow.fire_claim(run_id, FlowEvent::Claim, data, rec.version, &owner)
        .await
        .unwrap();
    flow.status(run_id).await.unwrap().unwrap()
}

#[tokio::test]
async fn cancel_while_running_stops_after_current_step() {
    let clock = TestClock::new();
    let entered = Arc::new(tokio::sync::Notify::new());
    let release = Arc::new(tokio::sync::Notify::new());
    let second = Arc::new(AtomicUsize::new(0));
    let (e, r, s) = (
        Arc::clone(&entered),
        Arc::clone(&release),
        Arc::clone(&second),
    );
    let definition = FlowDefinition::builder("cancel")
        .step("deploy", StepEffect::ExternalWrite, move |ctx| {
            let (e, r) = (Arc::clone(&e), Arc::clone(&r));
            Box::pin(async move {
                e.notify_one();
                r.notified().await;
                ok(json!({ "run": ctx.run_id }))
            })
        })
        .step("verify", StepEffect::ReadOnly, move |_| {
            let s = Arc::clone(&s);
            Box::pin(async move {
                s.fetch_add(1, Ordering::SeqCst);
                ok(json!({}))
            })
        })
        .retry_delay(RETRY_DELAY)
        .lease(LEASE)
        .build()
        .unwrap();
    let runner = flow(definition, &clock);
    runner.create("x-1", json!({})).await.unwrap();
    let cancelled = runner.cancel("x-1", "ops").await.unwrap();
    assert_eq!(cancelled.status, RunStatus::Cancelled);
    assert_eq!(
        runner.run("x-1").await.unwrap().status,
        RunStatus::Cancelled
    );

    runner.create("x-2", json!({})).await.unwrap();
    let driver = tokio::spawn({
        let runner = runner.clone();
        async move { runner.run("x-2").await }
    });
    entered.notified().await;
    let requested = runner.cancel("x-2", "ops").await.unwrap();
    assert_eq!(requested.status, RunStatus::Running);
    assert!(requested.cancel_requested);
    let history = runner.history("x-2", 10).await.unwrap();
    assert_eq!(history[0].event, "request_cancel");
    assert_eq!(history[0].actor.as_deref(), Some("ops"));

    release.notify_one();
    let stopped = driver.await.unwrap().unwrap();
    assert_eq!(stopped.status, RunStatus::Cancelled);
    assert_eq!(stopped.steps[0].status, StepStatus::Succeeded);
    assert_eq!(stopped.steps[1].status, StepStatus::Pending);
    assert_eq!(second.load(Ordering::SeqCst), 0);
    assert!(!stopped.cancel_requested);
}

#[tokio::test]
async fn long_step_renews_lease_while_running() {
    let clock = TestClock::new();
    let definition = FlowDefinition::builder("slow")
        .step("build", StepEffect::ReadOnly, |_| {
            Box::pin(async move {
                tokio::time::sleep(SLOW_STEP).await;
                ok(json!({ "built": true }))
            })
        })
        .retry_delay(RETRY_DELAY)
        .lease(SHORT_LEASE)
        .build()
        .unwrap();
    let handle = handle();
    let flow = flow_on(&handle, definition.clone(), &clock);
    flow.create("slow-1", json!({})).await.unwrap();
    let done = flow.run("slow-1").await.unwrap();
    assert_eq!(done.status, RunStatus::Succeeded);
    assert_eq!(done.steps[0].attempts, 1);
    let history = flow.history("slow-1", 50).await.unwrap();
    assert!(history.iter().any(|entry| entry.event == "heartbeat"));
}

#[tokio::test]
async fn fast_retries_and_steps_keep_lease_alive_beyond_initial_lease() {
    use super::super::definition::StepFailure;
    use std::time::Duration;

    let clock = TestClock::new();
    let handle = handle();
    let lease = Duration::from_secs(30);
    let step_clock = clock.clone();
    let probe_handle = handle.clone();
    let probe_clock = clock.clone();
    let attempts = Arc::new(AtomicUsize::new(0));
    let attempts_in_step = Arc::clone(&attempts);

    let build_def = |step_clock: Option<TestClock>,
                     attempts: Option<Arc<AtomicUsize>>,
                     probe_handle: Option<crate::state_machine::StateMachineHandle>,
                     probe_clock: Option<TestClock>| {
        FlowDefinition::builder("fast-retry")
            .step("deploy", StepEffect::ExternalWrite, move |_| {
                let c = step_clock.clone();
                Box::pin(async move {
                    if let Some(c) = c {
                        c.advance(12_000);
                    }
                    ok(json!({ "deployed": true }))
                })
            })
            .step("verify", StepEffect::ReadOnly, move |_| {
                let a = attempts.clone();
                let ph = probe_handle.clone();
                let pc = probe_clock.clone();
                Box::pin(async move {
                    let n = a
                        .as_ref()
                        .map(|a| a.fetch_add(1, Ordering::SeqCst) + 1)
                        .unwrap_or(1);
                    if let Some(pc) = &pc {
                        pc.advance(6_000);
                    }
                    if let (Some(ph), Some(pc)) = (ph, pc) {
                        let peer_def = FlowDefinition::builder("fast-retry")
                            .step("deploy", StepEffect::ExternalWrite, |_| {
                                Box::pin(async { ok(json!({})) })
                            })
                            .step("verify", StepEffect::ReadOnly, |_| {
                                Box::pin(async { ok(json!({})) })
                            })
                            .max_attempts(10)
                            .lease(lease)
                            .retry_delay(RETRY_DELAY)
                            .build()
                            .unwrap();
                        let peer = flow_on(&ph, peer_def, &pc);
                        let err = peer.run("fr-1").await.unwrap_err();
                        assert!(
                            matches!(err, FlowError::Busy { .. }),
                            "attempt {n}: active fast-retrying flow must not lose lease to peer, got {err:?}"
                        );
                    }
                    if n < 8 {
                        return Err(StepFailure::new("release.json 404"));
                    }
                    ok(json!({ "verified": true }))
                })
            })
            .max_attempts(10)
            .lease(lease)
            .retry_delay(RETRY_DELAY)
            .build()
            .unwrap()
    };

    let definition = build_def(
        Some(step_clock),
        Some(attempts_in_step),
        Some(probe_handle),
        Some(probe_clock),
    );
    let flow = flow_on(&handle, definition, &clock);
    flow.create("fr-1", json!({})).await.unwrap();
    let done = flow.run("fr-1").await.unwrap();
    assert_eq!(done.status, RunStatus::Succeeded);
    assert_eq!(done.steps[1].attempts, 8);
    assert_eq!(attempts.load(Ordering::SeqCst), 8);
}

#[tokio::test]
async fn long_retry_delay_renews_lease_while_waiting() {
    use super::super::definition::StepFailure;
    use std::time::Duration;

    let entered_first = Arc::new(tokio::sync::Notify::new());
    let hits = Arc::new(AtomicUsize::new(0));
    let (e, h) = (Arc::clone(&entered_first), Arc::clone(&hits));
    let lease = Duration::from_millis(60);
    let retry_delay = Duration::from_millis(200);
    let definition = FlowDefinition::builder("retry-sleep")
        .step("verify", StepEffect::ReadOnly, move |_| {
            let (e, h) = (Arc::clone(&e), Arc::clone(&h));
            Box::pin(async move {
                let call = h.fetch_add(1, Ordering::SeqCst) + 1;
                if call == 1 {
                    e.notify_one();
                    return Err(StepFailure::new("not propagated yet"));
                }
                ok(json!({ "ok": true }))
            })
        })
        .max_attempts(3)
        .lease(lease)
        .retry_delay(retry_delay)
        .build()
        .unwrap();
    let handle = handle();
    let first = handle.flow(definition.clone()).unwrap();
    let second = handle.flow(definition).unwrap();
    first.create("rs-1", json!({})).await.unwrap();

    let driver = tokio::spawn({
        let first = first.clone();
        async move { first.run("rs-1").await }
    });
    entered_first.notified().await;
    tokio::time::sleep(Duration::from_millis(110)).await;

    let busy = second.run("rs-1").await.unwrap_err();
    assert!(
        matches!(busy, FlowError::Busy { .. }),
        "lease must stay renewed during long retry_delay sleep, got {busy:?}"
    );

    let done = driver.await.unwrap().unwrap();
    assert_eq!(done.status, RunStatus::Succeeded);
    assert_eq!(done.steps[0].attempts, 2);
    let history = first.history("rs-1", 50).await.unwrap();
    assert!(history.iter().any(|entry| entry.event == "heartbeat"));
}

#[tokio::test]
async fn request_cancel_during_long_step_does_not_lose_lease() {
    let clock = TestClock::new();
    let entered = Arc::new(tokio::sync::Notify::new());
    let release = Arc::new(tokio::sync::Notify::new());
    let (e, r) = (Arc::clone(&entered), Arc::clone(&release));
    let definition = FlowDefinition::builder("cancel-heartbeat")
        .step("deploy", StepEffect::ExternalWrite, move |_| {
            let (e, r) = (Arc::clone(&e), Arc::clone(&r));
            Box::pin(async move {
                e.notify_one();
                r.notified().await;
                ok(json!({ "done": true }))
            })
        })
        .step("verify", StepEffect::ReadOnly, |_| {
            Box::pin(async { ok(json!({})) })
        })
        .lease(SHORT_LEASE)
        .retry_delay(RETRY_DELAY)
        .build()
        .unwrap();
    let handle = handle();
    let runner = flow_on(&handle, definition, &clock);
    runner.create("ch-1", json!({})).await.unwrap();

    let driver = tokio::spawn({
        let runner = runner.clone();
        async move { runner.run("ch-1").await }
    });
    entered.notified().await;
    runner.cancel("ch-1", "ops").await.unwrap();
    tokio::time::sleep(SLOW_STEP).await;
    release.notify_one();

    let stopped = driver.await.unwrap().unwrap();
    assert_eq!(stopped.status, RunStatus::Cancelled);
    assert_eq!(stopped.steps[0].status, StepStatus::Succeeded);
    assert_eq!(stopped.steps[1].status, StepStatus::Pending);
}
