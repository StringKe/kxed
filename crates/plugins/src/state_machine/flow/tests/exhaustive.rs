//! K-037（INV-04）流程租约接管安全性：穷举 `StepEffect(3) × StepEffect(3) × StepStatus(Pending|Running)` 全部 18 种组合。

use super::super::definition::FlowDefinition;
use super::super::error::FlowError;
use super::super::model::{FlowEvent, Lease, RunStatus, StepEffect, StepStatus};
use super::super::runner::Flow;
use super::{LEASE, RETRY_DELAY, TestClock, flow_on, handle, ok};
use serde_json::json;
use std::sync::Arc;
use std::sync::atomic::{AtomicUsize, Ordering};

const ALL_EFFECTS: [StepEffect; 3] = [
    StepEffect::ReadOnly,
    StepEffect::Idempotent,
    StepEffect::ExternalWrite,
];

const TAKEOVER_STATUSES: [StepStatus; 2] = [StepStatus::Pending, StepStatus::Running];

fn effect_index(effect: StepEffect) -> usize {
    match effect {
        StepEffect::ReadOnly => 0,
        StepEffect::Idempotent => 1,
        StepEffect::ExternalWrite => 2,
    }
}

fn single_step_def(name: &str, effect: StepEffect, calls: Arc<AtomicUsize>) -> FlowDefinition {
    FlowDefinition::builder(name)
        .step("publish", effect, move |_| {
            let calls = Arc::clone(&calls);
            Box::pin(async move {
                let n = calls.fetch_add(1, Ordering::SeqCst) + 1;
                ok(json!({ "call": n }))
            })
        })
        .retry_delay(RETRY_DELAY)
        .lease(LEASE)
        .build()
        .expect("valid single-step flow definition")
}

async fn seed_expired_lease_state(
    flow: &Flow,
    run_id: &str,
    stored_effect: StepEffect,
    step_status: StepStatus,
) {
    let rec = flow.load(run_id).await.expect("load created run");
    let mut data = rec.data.clone();
    let owner = "crashed-executor".to_owned();
    data.lease = Some(Lease {
        owner: owner.clone(),
        until_unix_ms: 1_000_000 + LEASE.as_millis() as i64,
    });
    data.steps[0].effect = stored_effect;
    data.steps[0].status = step_status;
    data.steps[0].attempts = u32::from(step_status == StepStatus::Running);
    flow.fire_claim(run_id, FlowEvent::Claim, data, rec.version, &owner)
        .await
        .expect("claim seeded state");
}

#[tokio::test]
async fn exhaustive_takeover_matrix_enforces_external_write_safety() {
    let mut checked_cases = 0usize;
    let mut halted_cases = 0usize;
    let mut auto_retried_running_cases = 0usize;
    let mut pending_executed_cases = 0usize;

    for stored_effect in ALL_EFFECTS {
        let _ = effect_index(stored_effect);
        for current_effect in ALL_EFFECTS {
            let _ = effect_index(current_effect);
            for step_status in TAKEOVER_STATUSES {
                checked_cases += 1;

                let clock = TestClock::new();
                let store = handle();
                let creator = flow_on(
                    &store,
                    single_step_def(
                        "inv04-exhaustive",
                        stored_effect,
                        Arc::new(AtomicUsize::new(0)),
                    ),
                    &clock,
                );
                creator.create("r-1", json!({})).await.expect("create run");
                seed_expired_lease_state(&creator, "r-1", stored_effect, step_status).await;

                let calls = Arc::new(AtomicUsize::new(0));
                let taker = flow_on(
                    &store,
                    single_step_def("inv04-exhaustive", current_effect, Arc::clone(&calls)),
                    &clock,
                );

                // 租约未过期时严禁接管。
                assert!(
                    matches!(taker.run("r-1").await, Err(FlowError::Busy { .. })),
                    "active lease must reject takeover for ({stored_effect:?}, {current_effect:?}, {step_status:?})"
                );
                assert_eq!(calls.load(Ordering::SeqCst), 0);

                // 推进时钟越过租约到期线，执行接管。
                clock.advance(LEASE.as_millis() as i64 + 1);
                let after = taker.run("r-1").await.expect("takeover run completes");

                match step_status {
                    StepStatus::Running => {
                        let involves_external_write = stored_effect == StepEffect::ExternalWrite
                            || current_effect == StepEffect::ExternalWrite;
                        if involves_external_write {
                            halted_cases += 1;
                            assert_eq!(
                                after.status,
                                RunStatus::Failed,
                                "Running + ExternalWrite must halt: stored={stored_effect:?}, current={current_effect:?}"
                            );
                            assert_eq!(after.steps[0].status, StepStatus::Failed);
                            assert_eq!(after.steps[0].attempts, 1);
                            assert_eq!(
                                calls.load(Ordering::SeqCst),
                                0,
                                "ExternalWrite step must never be auto-replayed on takeover"
                            );
                            assert!(
                                after.steps[0]
                                    .error
                                    .as_deref()
                                    .is_some_and(|msg| msg.contains("outcome unknown")),
                                "halted step must record unknown outcome"
                            );
                            assert!(
                                matches!(
                                    taker.run("r-1").await,
                                    Err(FlowError::NeedsResume { .. })
                                ),
                                "halted run must require explicit manual resume"
                            );
                        } else {
                            auto_retried_running_cases += 1;
                            assert_eq!(
                                after.status,
                                RunStatus::Succeeded,
                                "non-ExternalWrite Running step should auto-retry: stored={stored_effect:?}, current={current_effect:?}"
                            );
                            assert_eq!(after.steps[0].status, StepStatus::Succeeded);
                            assert_eq!(after.steps[0].effect, current_effect);
                            assert_eq!(after.steps[0].attempts, 2);
                            assert_eq!(calls.load(Ordering::SeqCst), 1);
                        }
                    }
                    StepStatus::Pending => {
                        pending_executed_cases += 1;
                        assert_eq!(
                            after.status,
                            RunStatus::Succeeded,
                            "Pending step has not executed yet and must proceed cleanly: stored={stored_effect:?}, current={current_effect:?}"
                        );
                        assert_eq!(after.steps[0].status, StepStatus::Succeeded);
                        assert_eq!(after.steps[0].effect, current_effect);
                        assert_eq!(after.steps[0].attempts, 1);
                        assert_eq!(calls.load(Ordering::SeqCst), 1);
                    }
                    other => panic!("unexpected status in exhaustive domain: {other:?}"),
                }
            }
        }
    }

    assert_eq!(
        checked_cases,
        ALL_EFFECTS.len() * ALL_EFFECTS.len() * TAKEOVER_STATUSES.len()
    );
    assert_eq!(halted_cases, 5);
    assert_eq!(auto_retried_running_cases, 4);
    assert_eq!(pending_executed_cases, 9);
}
