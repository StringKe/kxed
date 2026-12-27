use super::super::definition::FlowDefinition;
use super::super::error::FlowError;
use super::super::model::{FlowEvent, Lease, RunStatus, StepEffect, StepStatus};
use super::super::runner::Flow;
use super::{LEASE, RETRY_DELAY, TestClock, flow_on, handle, ok};
use serde_json::json;
use std::sync::Arc;
use std::sync::atomic::{AtomicUsize, Ordering};
use tokio::sync::Notify;

const EFFECTS: [StepEffect; 3] = [
    StepEffect::ReadOnly,
    StepEffect::Idempotent,
    StepEffect::ExternalWrite,
];

fn single_step_def(
    name: &str,
    effect: StepEffect,
    calls: Arc<AtomicUsize>,
    hang_first: Option<Arc<Notify>>,
) -> FlowDefinition {
    FlowDefinition::builder(name)
        .step("publish", effect, move |_| {
            let calls = Arc::clone(&calls);
            let hang_first = hang_first.clone();
            Box::pin(async move {
                let n = calls.fetch_add(1, Ordering::SeqCst) + 1;
                if n == 1
                    && let Some(notify) = hang_first
                {
                    notify.notify_one();
                    std::future::pending::<()>().await;
                }
                ok(json!({ "call": n }))
            })
        })
        .retry_delay(RETRY_DELAY)
        .lease(LEASE)
        .build()
        .unwrap()
}

async fn mark_step_running(flow: &Flow, run_id: &str, stored_effect: StepEffect) {
    let rec = flow.load(run_id).await.unwrap();
    let mut data = rec.data.clone();
    let owner = "crashed-executor".to_owned();
    data.lease = Some(Lease {
        owner: owner.clone(),
        until_unix_ms: 1_000_000 + LEASE.as_millis() as i64,
    });
    data.steps[0].effect = stored_effect;
    data.steps[0].status = StepStatus::Running;
    data.steps[0].attempts = 1;
    flow.fire_claim(run_id, FlowEvent::Claim, data, rec.version, &owner)
        .await
        .unwrap();
}

#[tokio::test]
async fn pending_step_updates_stored_effect_before_running_across_all_nine_pairs() {
    for old_effect in EFFECTS {
        for active_effect in EFFECTS {
            let clock = TestClock::new();
            let store = handle();
            let initial = single_step_def(
                "upgrade-pending",
                old_effect,
                Arc::new(AtomicUsize::new(0)),
                None,
            );
            let creator = flow_on(&store, initial, &clock);
            creator.create("r-1", json!({})).await.unwrap();

            let calls = Arc::new(AtomicUsize::new(0));
            let entered = Arc::new(Notify::new());
            let active_def = single_step_def(
                "upgrade-pending",
                active_effect,
                Arc::clone(&calls),
                Some(Arc::clone(&entered)),
            );
            let runner = flow_on(&store, active_def, &clock);
            let task = tokio::spawn({
                let runner = runner.clone();
                async move { runner.run("r-1").await }
            });
            entered.notified().await;
            task.abort();
            let _ = task.await;

            let running = runner.status("r-1").await.unwrap().unwrap();
            assert_eq!(running.steps[0].status, StepStatus::Running);
            assert_eq!(
                running.steps[0].effect, active_effect,
                "created={old_effect:?} active={active_effect:?} must persist active effect before executing"
            );
            assert!(matches!(
                runner.run("r-1").await,
                Err(FlowError::Busy { .. })
            ));

            clock.advance(LEASE.as_millis() as i64 + 1);
            let after = runner.run("r-1").await.unwrap();
            if active_effect == StepEffect::ExternalWrite {
                assert_eq!(after.status, RunStatus::Failed);
                assert_eq!(after.steps[0].status, StepStatus::Failed);
                assert_eq!(after.steps[0].attempts, 1);
                assert_eq!(calls.load(Ordering::SeqCst), 1);
                assert!(matches!(
                    runner.run("r-1").await,
                    Err(FlowError::NeedsResume { .. })
                ));
                let resumed = runner.resume("r-1", "ops").await.unwrap();
                assert_eq!(resumed.status, RunStatus::Succeeded);
                assert_eq!(calls.load(Ordering::SeqCst), 2);
            } else {
                assert_eq!(after.status, RunStatus::Succeeded);
                assert_eq!(after.steps[0].attempts, 2);
                assert_eq!(calls.load(Ordering::SeqCst), 2);
            }
        }
    }
}

#[tokio::test]
async fn unknown_running_outcome_stops_when_either_stored_or_current_is_external_write() {
    for stored_effect in EFFECTS {
        for current_effect in EFFECTS {
            let clock = TestClock::new();
            let store = handle();
            let initial = single_step_def(
                "upgrade-running",
                stored_effect,
                Arc::new(AtomicUsize::new(0)),
                None,
            );
            let creator = flow_on(&store, initial, &clock);
            creator.create("r-1", json!({})).await.unwrap();
            mark_step_running(&creator, "r-1", stored_effect).await;

            let calls = Arc::new(AtomicUsize::new(0));
            let takeover_def =
                single_step_def("upgrade-running", current_effect, Arc::clone(&calls), None);
            let taker = flow_on(&store, takeover_def, &clock);

            clock.advance(LEASE.as_millis() as i64 + 1);
            let after = taker.run("r-1").await.unwrap();
            let expects_manual = stored_effect == StepEffect::ExternalWrite
                || current_effect == StepEffect::ExternalWrite;
            if expects_manual {
                assert_eq!(
                    after.status,
                    RunStatus::Failed,
                    "stored={stored_effect:?} current={current_effect:?} must halt for manual resume"
                );
                assert_eq!(after.steps[0].status, StepStatus::Failed);
                assert_eq!(after.steps[0].attempts, 1);
                assert_eq!(calls.load(Ordering::SeqCst), 0);
                assert!(
                    after.steps[0]
                        .error
                        .as_deref()
                        .unwrap()
                        .contains("outcome unknown")
                );
                assert!(matches!(
                    taker.run("r-1").await,
                    Err(FlowError::NeedsResume { .. })
                ));
            } else {
                assert_eq!(
                    after.status,
                    RunStatus::Succeeded,
                    "stored={stored_effect:?} current={current_effect:?} should auto-retry"
                );
                assert_eq!(after.steps[0].effect, current_effect);
                assert_eq!(after.steps[0].attempts, 2);
                assert_eq!(calls.load(Ordering::SeqCst), 1);
            }
        }
    }
}

struct MixedCounts {
    read: Arc<AtomicUsize>,
    prepare: Arc<AtomicUsize>,
    publish: Arc<AtomicUsize>,
    notify: Arc<AtomicUsize>,
}

impl MixedCounts {
    fn new() -> Self {
        Self {
            read: Arc::new(AtomicUsize::new(0)),
            prepare: Arc::new(AtomicUsize::new(0)),
            publish: Arc::new(AtomicUsize::new(0)),
            notify: Arc::new(AtomicUsize::new(0)),
        }
    }
}

fn mixed_def(
    name: &str,
    publish_effect: StepEffect,
    counts: &MixedCounts,
    hang_publish_first: Option<Arc<Notify>>,
) -> FlowDefinition {
    let r = Arc::clone(&counts.read);
    let p = Arc::clone(&counts.prepare);
    let w = Arc::clone(&counts.publish);
    let n = Arc::clone(&counts.notify);
    FlowDefinition::builder(name)
        .step("read", StepEffect::ReadOnly, move |_| {
            let r = Arc::clone(&r);
            Box::pin(async move {
                r.fetch_add(1, Ordering::SeqCst);
                ok(json!({ "read": true }))
            })
        })
        .step("prepare", StepEffect::Idempotent, move |_| {
            let p = Arc::clone(&p);
            Box::pin(async move {
                p.fetch_add(1, Ordering::SeqCst);
                ok(json!({ "prepared": true }))
            })
        })
        .step("publish", publish_effect, move |_| {
            let w = Arc::clone(&w);
            let hang = hang_publish_first.clone();
            Box::pin(async move {
                let call = w.fetch_add(1, Ordering::SeqCst) + 1;
                if call == 1
                    && let Some(notify) = hang
                {
                    notify.notify_one();
                    std::future::pending::<()>().await;
                }
                ok(json!({ "published": call }))
            })
        })
        .step("notify", StepEffect::ReadOnly, move |_| {
            let n = Arc::clone(&n);
            Box::pin(async move {
                n.fetch_add(1, Ordering::SeqCst);
                ok(json!({ "notified": true }))
            })
        })
        .retry_delay(RETRY_DELAY)
        .lease(LEASE)
        .build()
        .unwrap()
}

#[tokio::test]
async fn mixed_effects_preserve_succeeded_prefix_halt_unknown_write_and_block_tail() {
    for old_publish in [StepEffect::ReadOnly, StepEffect::Idempotent] {
        let clock = TestClock::new();
        let store = handle();
        let unused = MixedCounts::new();
        let creator = flow_on(
            &store,
            mixed_def("mixed-write", old_publish, &unused, None),
            &clock,
        );
        creator.create("m-1", json!({})).await.unwrap();

        let counts = MixedCounts::new();
        let entered = Arc::new(Notify::new());
        let active = flow_on(
            &store,
            mixed_def(
                "mixed-write",
                StepEffect::ExternalWrite,
                &counts,
                Some(Arc::clone(&entered)),
            ),
            &clock,
        );
        let task = tokio::spawn({
            let active = active.clone();
            async move { active.run("m-1").await }
        });
        entered.notified().await;
        task.abort();
        let _ = task.await;

        clock.advance(LEASE.as_millis() as i64 + 1);
        let stopped = active.run("m-1").await.unwrap();
        assert_eq!(stopped.status, RunStatus::Failed);
        assert_eq!(stopped.steps[0].status, StepStatus::Succeeded);
        assert_eq!(stopped.steps[1].status, StepStatus::Succeeded);
        assert_eq!(stopped.steps[2].status, StepStatus::Failed);
        assert_eq!(stopped.steps[2].effect, StepEffect::ExternalWrite);
        assert_eq!(stopped.steps[3].status, StepStatus::Pending);
        assert_eq!(counts.read.load(Ordering::SeqCst), 1);
        assert_eq!(counts.prepare.load(Ordering::SeqCst), 1);
        assert_eq!(counts.publish.load(Ordering::SeqCst), 1);
        assert_eq!(counts.notify.load(Ordering::SeqCst), 0);

        let downgraded = flow_on(
            &store,
            mixed_def("mixed-write", StepEffect::ReadOnly, &counts, None),
            &clock,
        );
        assert!(matches!(
            downgraded.run("m-1").await,
            Err(FlowError::NeedsResume { .. })
        ));

        let resumed = active.resume("m-1", "alice").await.unwrap();
        assert_eq!(resumed.status, RunStatus::Succeeded);
        assert_eq!(counts.read.load(Ordering::SeqCst), 1);
        assert_eq!(counts.prepare.load(Ordering::SeqCst), 1);
        assert_eq!(counts.publish.load(Ordering::SeqCst), 2);
        assert_eq!(counts.notify.load(Ordering::SeqCst), 1);
    }

    let clock = TestClock::new();
    let store = handle();
    let counts = MixedCounts::new();
    let entered = Arc::new(Notify::new());
    let runner = flow_on(
        &store,
        mixed_def(
            "mixed-idem",
            StepEffect::Idempotent,
            &counts,
            Some(Arc::clone(&entered)),
        ),
        &clock,
    );
    runner.create("m-2", json!({})).await.unwrap();
    let task = tokio::spawn({
        let runner = runner.clone();
        async move { runner.run("m-2").await }
    });
    entered.notified().await;
    task.abort();
    let _ = task.await;

    clock.advance(LEASE.as_millis() as i64 + 1);
    let done = runner.run("m-2").await.unwrap();
    assert_eq!(done.status, RunStatus::Succeeded);
    assert_eq!(counts.read.load(Ordering::SeqCst), 1);
    assert_eq!(counts.prepare.load(Ordering::SeqCst), 1);
    assert_eq!(counts.publish.load(Ordering::SeqCst), 2);
    assert_eq!(counts.notify.load(Ordering::SeqCst), 1);
}
