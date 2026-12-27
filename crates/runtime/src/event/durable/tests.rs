use super::error::EmitError;
use super::key::{idempotency_key, keyed_event_id, next_event_id};
#[cfg(feature = "task-sql")]
use super::publication::submit_together;
use super::publication::{Prepared, submit_each};
use super::task::DurableEventDelivery;
use crate::event::Bytes;
use crate::task::storage::TaskStoreError;
use crate::task::{IdempotencyKey, TaskId, TaskSubmitError};
use kxed_core::{AppErr, CallFailure, CallRetry, FailureClass, StatusCode};
use std::collections::HashSet;
use std::sync::Mutex;
use std::sync::atomic::{AtomicU32, Ordering};
use std::time::Duration;

fn delivery(handler: &str) -> DurableEventDelivery {
    DurableEventDelivery {
        event: "Audited".to_owned(),
        handler: handler.to_owned(),
        payload: Bytes::from_static(b"payload"),
    }
}

fn prepared_for(handlers: &[&str], event_id: &[u8; 32]) -> Prepared {
    handlers
        .iter()
        .map(|handler| (delivery(handler), idempotency_key(event_id, handler)))
        .collect()
}

fn unknown_error() -> TaskSubmitError {
    TaskSubmitError::Storage(TaskStoreError::CommitUnknown(TaskId::from_bytes([1; 16])))
}

fn overloaded_error() -> TaskSubmitError {
    TaskSubmitError::Storage(TaskStoreError::Overloaded)
}

#[tokio::test(start_paused = true)]
async fn commit_unknown_wins_over_not_executed_regardless_of_order_or_timing() {
    let cases = [
        (
            "overload-then-unknown, overload-first",
            [true, false],
            [10, 80],
        ),
        (
            "overload-then-unknown, unknown-first",
            [true, false],
            [80, 10],
        ),
        (
            "unknown-then-overload, unknown-first",
            [false, true],
            [10, 80],
        ),
        (
            "unknown-then-overload, overload-first",
            [false, true],
            [80, 10],
        ),
    ];

    for (label, is_overload, delays_ms) in cases {
        let deliveries = prepared_for(&["alpha", "beta"], &next_event_id());
        let mut idx = 0;
        let err = submit_each(deliveries, |_, _| {
            let i = idx;
            idx += 1;
            let overload = is_overload[i];
            let delay = Duration::from_millis(delays_ms[i]);
            async move {
                tokio::time::sleep(delay).await;
                if overload {
                    Err(overloaded_error())
                } else {
                    Err(unknown_error())
                }
            }
        })
        .await
        .expect_err(label);

        assert!(
            matches!(
                err,
                EmitError::Submit(TaskSubmitError::Storage(TaskStoreError::CommitUnknown(_)))
            ),
            "{label}: got {err:?}"
        );
        assert_eq!(err.class(), FailureClass::Indeterminate, "{label}");
        assert!(err.may_have_executed(), "{label}");
        let app: AppErr = err.into();
        assert_eq!(app.status(), StatusCode::GATEWAY_TIMEOUT, "{label}");
        assert_eq!(app.code(), Some("task_commit_unknown"), "{label}");
        assert_eq!(app.class(), FailureClass::Indeterminate, "{label}");
        assert!(app.may_have_executed(), "{label}");
    }
}

#[tokio::test]
async fn unkeyed_call_retry_stops_after_one_attempt_when_commit_unknown_is_present() {
    for overload_first in [true, false] {
        let persisted = Mutex::new(Vec::<String>::new());
        let attempt = AtomicU32::new(0);
        let outcome = CallRetry::new(2)
            .run_counted(|| {
                let round = attempt.fetch_add(1, Ordering::SeqCst);
                let deliveries = prepared_for(&["alpha", "beta"], &next_event_id());
                let persisted = &persisted;
                async move {
                    let mut idx = 0;
                    submit_each(deliveries, |task, key| {
                        let i = idx;
                        idx += 1;
                        async move {
                            if round > 0 {
                                persisted
                                    .lock()
                                    .unwrap()
                                    .push(format!("{}:{key}", task.handler));
                                return Ok(());
                            }
                            let is_overload = (i == 0) == overload_first;
                            if is_overload {
                                Err(overloaded_error())
                            } else {
                                persisted
                                    .lock()
                                    .unwrap()
                                    .push(format!("{}:{key}", task.handler));
                                Err(unknown_error())
                            }
                        }
                    })
                    .await
                }
            })
            .await;

        let failed = outcome.expect_err("non-idempotent CallRetry must not retry CommitUnknown");
        assert_eq!(failed.attempts, 1, "overload_first={overload_first}");
        assert_eq!(failed.value.class(), FailureClass::Indeterminate);
        assert!(failed.value.may_have_executed());
        let recorded = persisted.into_inner().unwrap();
        assert_eq!(
            recorded.len(),
            1,
            "unknown subscriber must not be duplicated: {recorded:?}"
        );
    }
}

#[tokio::test]
async fn all_rejected_stays_not_executed_and_retries_to_success() {
    let persisted = Mutex::new(Vec::<String>::new());
    let attempt = AtomicU32::new(0);
    let retried = CallRetry::new(2)
        .run_counted(|| {
            let round = attempt.fetch_add(1, Ordering::SeqCst);
            let deliveries = prepared_for(&["alpha", "beta"], &next_event_id());
            let persisted = &persisted;
            async move {
                submit_each(deliveries, |task, _| async move {
                    if round == 0 {
                        Err(overloaded_error())
                    } else {
                        persisted.lock().unwrap().push(task.handler);
                        Ok(())
                    }
                })
                .await
            }
        })
        .await
        .expect("all NotExecuted failures should retry and succeed");

    assert_eq!(retried.attempts, 2);
    let mut recorded = persisted.into_inner().unwrap();
    recorded.sort();
    assert_eq!(recorded, vec!["alpha", "beta"]);
}

#[tokio::test]
async fn settled_failure_is_not_masked_by_not_executed() {
    for overload_first in [true, false] {
        let deliveries = prepared_for(&["alpha", "beta"], &next_event_id());
        let mut idx = 0;
        let err = submit_each(deliveries, |_, _| {
            let i = idx;
            idx += 1;
            let is_overload = (i == 0) == overload_first;
            std::future::ready(if is_overload {
                Err(overloaded_error())
            } else {
                Err(TaskSubmitError::IdempotencyConflict)
            })
        })
        .await
        .expect_err("settled error should not be masked");

        assert!(
            matches!(err, EmitError::Submit(TaskSubmitError::IdempotencyConflict)),
            "overload_first={overload_first}: {err:?}"
        );
        assert_eq!(err.class(), FailureClass::Settled);
        assert!(!err.may_have_executed());
    }
}

#[tokio::test]
async fn partial_admission_keeps_confirmed_list_and_prefers_unknown_error() {
    type Outcome = Result<(), fn() -> TaskSubmitError>;
    struct PartialCase {
        label: &'static str,
        outcomes: &'static [Outcome],
        admitted: &'static [&'static str],
        expect_unknown_inner: bool,
    }

    let cases = [
        PartialCase {
            label: "ok+overload",
            outcomes: &[Ok(()), Err(overloaded_error)],
            admitted: &["alpha"],
            expect_unknown_inner: false,
        },
        PartialCase {
            label: "overload+ok",
            outcomes: &[Err(overloaded_error), Ok(())],
            admitted: &["beta"],
            expect_unknown_inner: false,
        },
        PartialCase {
            label: "ok+unknown",
            outcomes: &[Ok(()), Err(unknown_error)],
            admitted: &["alpha"],
            expect_unknown_inner: true,
        },
        PartialCase {
            label: "unknown+ok",
            outcomes: &[Err(unknown_error), Ok(())],
            admitted: &["beta"],
            expect_unknown_inner: true,
        },
        PartialCase {
            label: "ok+overload+unknown",
            outcomes: &[Ok(()), Err(overloaded_error), Err(unknown_error)],
            admitted: &["alpha"],
            expect_unknown_inner: true,
        },
    ];

    for case in cases {
        let names = ["alpha", "beta", "gamma"];
        let deliveries = prepared_for(&names[..case.outcomes.len()], &next_event_id());
        let mut idx = 0;
        let err = submit_each(deliveries, |_, _| {
            let outcome = case.outcomes[idx];
            idx += 1;
            std::future::ready(outcome.map_err(|build| build()))
        })
        .await
        .expect_err(case.label);

        let display = err.to_string();
        assert!(
            !display.contains("deliver only the rest"),
            "{}: display must not claim all unlisted subscribers failed: {display}",
            case.label
        );
        assert_eq!(err.class(), FailureClass::Indeterminate, "{}", case.label);
        assert!(err.may_have_executed(), "{}", case.label);

        let EmitError::PartiallyAdmitted { admitted, error } = &err else {
            panic!("{}: expected PartiallyAdmitted, got {err:?}", case.label);
        };
        let expected: Vec<String> = case.admitted.iter().map(|s| (*s).to_owned()).collect();
        assert_eq!(admitted, &expected, "{}", case.label);
        assert_eq!(
            matches!(
                error,
                TaskSubmitError::Storage(TaskStoreError::CommitUnknown(_))
            ),
            case.expect_unknown_inner,
            "{}: inner error was {error:?}",
            case.label
        );

        let app: AppErr = err.into();
        assert_eq!(app.status(), StatusCode::GATEWAY_TIMEOUT, "{}", case.label);
        assert_eq!(
            app.code(),
            Some("event_partially_admitted"),
            "{}",
            case.label
        );
        assert_eq!(
            app.detail("admitted"),
            Some(expected.join(",").as_str()),
            "{}",
            case.label
        );
    }
}

#[tokio::test]
async fn keyed_resend_deduplicates_unknown_admission_and_admits_rejected_subscriber() {
    let key = IdempotencyKey::new("order-k024").expect("key");
    let event_id = keyed_event_id("Audited", &key);
    let store = Mutex::new(HashSet::<String>::new());
    let executions = Mutex::new(Vec::<String>::new());
    let attempt = AtomicU32::new(0);

    let first_err = CallRetry::new(2)
        .run_counted(|| {
            let round = attempt.fetch_add(1, Ordering::SeqCst);
            let deliveries = prepared_for(&["alpha", "beta"], &event_id);
            let store = &store;
            let executions = &executions;
            async move {
                let mut idx = 0;
                submit_each(deliveries, |task, delivery_key| {
                    let i = idx;
                    idx += 1;
                    async move {
                        if round == 0 && i == 0 {
                            return Err(overloaded_error());
                        }
                        if store.lock().unwrap().insert(delivery_key) {
                            executions.lock().unwrap().push(task.handler);
                        }
                        if round == 0 && i == 1 {
                            Err(unknown_error())
                        } else {
                            Ok(())
                        }
                    }
                })
                .await
            }
        })
        .await
        .expect_err("non-idempotent retry must stop on CommitUnknown");
    assert_eq!(first_err.attempts, 1);
    assert_eq!(first_err.value.class(), FailureClass::Indeterminate);

    let retried = CallRetry::new(2)
        .idempotent()
        .run_counted(|| {
            let deliveries = prepared_for(&["alpha", "beta"], &event_id);
            let store = &store;
            let executions = &executions;
            async move {
                submit_each(deliveries, |task, delivery_key| async move {
                    if store.lock().unwrap().insert(delivery_key) {
                        executions.lock().unwrap().push(task.handler);
                    }
                    Ok(())
                })
                .await
            }
        })
        .await
        .expect("keyed idempotent resend fills missing subscriber");
    assert_eq!(retried.attempts, 1);

    let mut ran = executions.into_inner().unwrap();
    ran.sort();
    assert_eq!(ran, vec!["alpha", "beta"]);
}

#[cfg(feature = "task-sql")]
#[tokio::test]
async fn transactional_submit_together_keeps_not_executed_without_partial_admission() {
    let deliveries = prepared_for(&["alpha", "beta"], &next_event_id());
    let mut idx = 0;
    let err = submit_together(deliveries, |_, _| {
        let i = idx;
        idx += 1;
        std::future::ready(if i == 0 {
            Ok(())
        } else {
            Err(overloaded_error())
        })
    })
    .await
    .expect_err("second delivery fails in transaction");
    assert!(matches!(
        err,
        EmitError::Submit(TaskSubmitError::Storage(TaskStoreError::Overloaded))
    ));
    assert_eq!(err.class(), FailureClass::NotExecuted);
    assert!(!err.may_have_executed());
}
