use super::error::EmitError;
use super::key::{idempotency_key, next_event_id};
use super::publication::{Prepared, submit_each};
use super::task::DurableEventDelivery;
use crate::event::Bytes;
use crate::task::storage::TaskStoreError;
use crate::task::{CronScheduleId, TaskId, TaskSubmitError};
use kxed_core::{CallFailure, FailureClass};
use proptest::collection::vec;
use proptest::prelude::*;
use std::collections::BTreeSet;
use std::sync::Mutex;

const IN_FLIGHT_WINDOW: usize = 8;

fn arb_not_executed_error() -> impl Strategy<Value = TaskSubmitError> {
    prop_oneof![
        Just(TaskSubmitError::Closed),
        Just(TaskSubmitError::NoExecutor),
        Just(TaskSubmitError::AdmissionTimeout),
        Just(TaskSubmitError::ResultsFull),
        Just(TaskSubmitError::Storage(TaskStoreError::Unavailable)),
        Just(TaskSubmitError::Storage(TaskStoreError::Overloaded)),
    ]
}

fn arb_settled_error() -> impl Strategy<Value = TaskSubmitError> {
    prop_oneof![
        Just(TaskSubmitError::TooLarge),
        Just(TaskSubmitError::IdempotencyConflict),
        Just(TaskSubmitError::CancelledBeforeAdmission),
        Just(TaskSubmitError::ForbiddenOrigin),
        Just(TaskSubmitError::Serialization),
        Just(TaskSubmitError::Storage(
            TaskStoreError::IdempotencyConflict
        )),
        Just(TaskSubmitError::Storage(TaskStoreError::CorruptRecord)),
        Just(TaskSubmitError::Storage(TaskStoreError::InvalidRecord)),
    ]
}

fn arb_indeterminate_error() -> impl Strategy<Value = TaskSubmitError> {
    prop_oneof![
        any::<[u8; 16]>().prop_map(|bytes| TaskSubmitError::Storage(
            TaskStoreError::CommitUnknown(TaskId::from_bytes(bytes),)
        )),
        any::<[u8; 16]>().prop_map(|bytes| {
            TaskSubmitError::Storage(TaskStoreError::CronCommitUnknown(
                CronScheduleId::from_bytes(bytes),
            ))
        }),
    ]
}

fn arb_submit_error() -> impl Strategy<Value = TaskSubmitError> {
    prop_oneof![
        arb_not_executed_error(),
        arb_settled_error(),
        arb_indeterminate_error(),
    ]
}

fn arb_outcome() -> impl Strategy<Value = Result<(), TaskSubmitError>> {
    prop_oneof![
        2 => Just(Ok(())),
        1 => arb_not_executed_error().prop_map(Err),
        1 => arb_settled_error().prop_map(Err),
        1 => arb_indeterminate_error().prop_map(Err),
    ]
}

fn expected_priority(error: &TaskSubmitError) -> u8 {
    if error.may_have_executed() || error.class() == FailureClass::Indeterminate {
        2
    } else if error.class() == FailureClass::Settled {
        1
    } else {
        0
    }
}

fn emit_error_priority(error: &EmitError) -> u8 {
    if error.may_have_executed() || error.class() == FailureClass::Indeterminate {
        2
    } else if error.class() == FailureClass::Settled {
        1
    } else {
        0
    }
}

fn extract_submit_error(error: EmitError) -> TaskSubmitError {
    match error {
        EmitError::Submit(inner) | EmitError::PartiallyAdmitted { error: inner, .. } => inner,
        EmitError::TransactionUnsupported => TaskSubmitError::TransactionUnsupported,
        other => panic!("unexpected EmitError from submit_each: {other:?}"),
    }
}

fn prepared_from_names(names: &[String]) -> Prepared {
    let event_id = next_event_id();
    names
        .iter()
        .map(|handler| {
            let delivery = DurableEventDelivery {
                event: "PropAudited".to_owned(),
                handler: handler.clone(),
                payload: Bytes::from_static(b"prop-payload"),
            };
            (delivery, idempotency_key(&event_id, handler))
        })
        .collect()
}

fn run_submit_each_with_yields(
    entries: &[(String, Result<(), TaskSubmitError>, u8)],
) -> (Result<(), EmitError>, Vec<usize>) {
    let names: Vec<String> = entries.iter().map(|(name, ..)| name.clone()).collect();
    let deliveries = prepared_from_names(&names);
    let invoked = Mutex::new(Vec::<usize>::new());
    let runtime = tokio::runtime::Builder::new_current_thread()
        .build()
        .expect("tokio current-thread runtime");
    let result = runtime.block_on(async {
        let mut cursor = 0usize;
        submit_each(deliveries, |_, _| {
            let index = cursor;
            cursor += 1;
            invoked.lock().expect("invoked lock").push(index);
            let outcome = entries[index].1.clone();
            let yields = entries[index].2;
            async move {
                for _ in 0..yields {
                    tokio::task::yield_now().await;
                }
                outcome
            }
        })
        .await
    });
    let mut indices = invoked.into_inner().expect("invoked lock");
    indices.sort_unstable();
    (result, indices)
}

fn aggregate_errors(errors: &[TaskSubmitError]) -> (EmitError, TaskSubmitError) {
    let entries: Vec<(String, Result<(), TaskSubmitError>, u8)> = errors
        .iter()
        .enumerate()
        .map(|(idx, error)| (format!("sub-{idx}"), Err(error.clone()), 0))
        .collect();
    let (result, _) = run_submit_each_with_yields(&entries);
    let emit_err = result.expect_err("all-error batch must fail");
    let inner = match &emit_err {
        EmitError::Submit(error) => error.clone(),
        EmitError::TransactionUnsupported => TaskSubmitError::TransactionUnsupported,
        other => panic!("all-error batch must not produce {other:?}"),
    };
    (emit_err, inner)
}

/// 历史旧逻辑对照组：按订阅顺序保留第一条错误，覆盖后续更高严重度的失败。
fn legacy_select_first_error(
    entries: &[(String, Result<(), TaskSubmitError>)],
) -> Result<(), EmitError> {
    let mut admitted = Vec::new();
    let mut first_failure = None;
    for (handler, outcome) in entries {
        match outcome {
            Ok(()) => admitted.push(handler.clone()),
            Err(error) => {
                first_failure.get_or_insert_with(|| error.clone());
            }
        }
    }
    match first_failure {
        None => Ok(()),
        Some(TaskSubmitError::TransactionUnsupported) => Err(EmitError::TransactionUnsupported),
        Some(error) if !admitted.is_empty() => {
            Err(EmitError::PartiallyAdmitted { admitted, error })
        }
        Some(error) => Err(EmitError::Submit(error)),
    }
}

fn permute<T: Clone>(items: &[T], order: &[usize]) -> Vec<T> {
    order.iter().map(|&idx| items[idx].clone()).collect()
}

type WindowedOutcome = (Result<(), TaskSubmitError>, u8);

fn arb_windowed_outcomes_and_perm() -> impl Strategy<Value = (Vec<WindowedOutcome>, Vec<usize>)> {
    vec((arb_outcome(), 0u8..=3), 1..=IN_FLIGHT_WINDOW).prop_flat_map(|items| {
        let len = items.len();
        let perm = Just((0..len).collect::<Vec<usize>>()).prop_shuffle();
        (Just(items), perm)
    })
}

proptest! {
    #![proptest_config(ProptestConfig::with_cases(256))]

    #[test]
    fn proptest_failure_priority_aggregation_is_commutative_and_associative(
        e1 in arb_submit_error(),
        e2 in arb_submit_error(),
        e3 in arb_submit_error(),
        chunk_a in vec(arb_submit_error(), 1..=2),
        chunk_b in vec(arb_submit_error(), 1..=2),
        chunk_c in vec(arb_submit_error(), 1..=2),
    ) {
        let (ab_emit, ab_inner) = aggregate_errors(&[e1.clone(), e2.clone()]);
        let (ba_emit, ba_inner) = aggregate_errors(&[e2.clone(), e1.clone()]);
        prop_assert_eq!(ab_emit.class(), ba_emit.class());
        prop_assert_eq!(ab_emit.may_have_executed(), ba_emit.may_have_executed());
        prop_assert_eq!(expected_priority(&ab_inner), expected_priority(&ba_inner));

        let (_, bc_inner) = aggregate_errors(&[e2.clone(), e3.clone()]);
        let (left_emit, left_inner) = aggregate_errors(&[ab_inner, e3.clone()]);
        let (right_emit, right_inner) = aggregate_errors(&[e1.clone(), bc_inner]);
        let (flat_emit, flat_inner) = aggregate_errors(&[e1, e2, e3]);
        prop_assert_eq!(left_emit.class(), right_emit.class());
        prop_assert_eq!(left_emit.class(), flat_emit.class());
        prop_assert_eq!(left_emit.may_have_executed(), right_emit.may_have_executed());
        prop_assert_eq!(left_emit.may_have_executed(), flat_emit.may_have_executed());
        prop_assert_eq!(expected_priority(&left_inner), expected_priority(&right_inner));
        prop_assert_eq!(expected_priority(&left_inner), expected_priority(&flat_inner));

        let (_, a_win) = aggregate_errors(&chunk_a);
        let (_, b_win) = aggregate_errors(&chunk_b);
        let (_, c_win) = aggregate_errors(&chunk_c);
        let (_, ab_win) = aggregate_errors(&[a_win.clone(), b_win.clone()]);
        let (_, bc_win) = aggregate_errors(&[b_win, c_win.clone()]);
        let (lhs_emit, lhs_inner) = aggregate_errors(&[ab_win, c_win]);
        let (rhs_emit, rhs_inner) = aggregate_errors(&[a_win, bc_win]);
        let mut combined = Vec::new();
        combined.extend(chunk_a);
        combined.extend(chunk_b);
        combined.extend(chunk_c);
        let (all_emit, all_inner) = aggregate_errors(&combined);
        prop_assert_eq!(lhs_emit.class(), rhs_emit.class());
        prop_assert_eq!(lhs_emit.class(), all_emit.class());
        prop_assert_eq!(lhs_emit.may_have_executed(), all_emit.may_have_executed());
        prop_assert_eq!(expected_priority(&lhs_inner), expected_priority(&rhs_inner));
        prop_assert_eq!(expected_priority(&lhs_inner), expected_priority(&all_inner));
    }

    #[test]
    fn proptest_permutation_and_completion_order_invariance(
        (items, perm) in arb_windowed_outcomes_and_perm(),
    ) {
        let base: Vec<(String, Result<(), TaskSubmitError>, u8)> = items
            .into_iter()
            .enumerate()
            .map(|(idx, (outcome, yields))| (format!("sub-{idx}"), outcome, yields))
            .collect();
        let shuffled = permute(&base, &perm);

        let (res_a, invoked_a) = run_submit_each_with_yields(&base);
        let (res_b, invoked_b) = run_submit_each_with_yields(&shuffled);
        prop_assert_eq!(invoked_a.len(), base.len());
        prop_assert_eq!(invoked_b.len(), shuffled.len());

        match (res_a, res_b) {
            (Ok(()), Ok(())) => {}
            (
                Err(EmitError::PartiallyAdmitted {
                    admitted: adm_a,
                    error: err_a,
                }),
                Err(EmitError::PartiallyAdmitted {
                    admitted: adm_b,
                    error: err_b,
                }),
            ) => {
                let set_a: BTreeSet<String> = adm_a.into_iter().collect();
                let set_b: BTreeSet<String> = adm_b.into_iter().collect();
                prop_assert_eq!(set_a, set_b);
                prop_assert_eq!(expected_priority(&err_a), expected_priority(&err_b));
            }
            (Err(err_a), Err(err_b)) => {
                let partial_a = matches!(err_a, EmitError::PartiallyAdmitted { .. });
                let partial_b = matches!(err_b, EmitError::PartiallyAdmitted { .. });
                prop_assert!(!partial_a);
                prop_assert!(!partial_b);
                prop_assert_eq!(err_a.class(), err_b.class());
                prop_assert_eq!(err_a.may_have_executed(), err_b.may_have_executed());
                prop_assert_eq!(emit_error_priority(&err_a), emit_error_priority(&err_b));
            }
            (lhs, rhs) => {
                prop_assert!(false, "permutation changed outcome shape: lhs={lhs:?}, rhs={rhs:?}");
            }
        }
    }

    #[test]
    fn proptest_arbitrary_length_classification_and_retry_gate(
        outcomes in vec(arb_outcome(), 1..=24),
    ) {
        let entries: Vec<(String, Result<(), TaskSubmitError>, u8)> = outcomes
            .iter()
            .enumerate()
            .map(|(idx, outcome)| (format!("sub-{idx}"), outcome.clone(), 0))
            .collect();
        let (result, invoked) = run_submit_each_with_yields(&entries);

        let settled_ok: Vec<String> = invoked
            .iter()
            .filter(|&&idx| outcomes[idx].is_ok())
            .map(|&idx| format!("sub-{idx}"))
            .collect();
        let settled_errs: Vec<&TaskSubmitError> = invoked
            .iter()
            .filter_map(|&idx| outcomes[idx].as_ref().err())
            .collect();

        if settled_errs.is_empty() {
            prop_assert!(result.is_ok());
            prop_assert_eq!(invoked.len(), outcomes.len());
            return Ok(());
        }

        let err = result.expect_err("batch with errors must return Err");
        let max_priority = settled_errs
            .iter()
            .map(|error| expected_priority(error))
            .max()
            .expect("non-empty settled errors");

        if !settled_ok.is_empty() {
            match &err {
                EmitError::PartiallyAdmitted { admitted, error } => {
                    prop_assert_eq!(admitted, &settled_ok);
                    prop_assert_eq!(expected_priority(error), max_priority);
                    prop_assert_eq!(err.class(), FailureClass::Indeterminate);
                    prop_assert!(err.may_have_executed());
                }
                EmitError::TransactionUnsupported => {
                    prop_assert_eq!(max_priority, 1);
                    prop_assert_eq!(err.class(), FailureClass::Settled);
                    prop_assert!(!err.may_have_executed());
                }
                other => {
                    prop_assert!(false, "partial admission returned unexpected variant: {other:?}");
                }
            }
            return Ok(());
        }

        let has_indeterminate = settled_errs
            .iter()
            .any(|error| error.may_have_executed() || error.class() == FailureClass::Indeterminate);
        let all_not_executed = settled_errs
            .iter()
            .all(|error| error.class() == FailureClass::NotExecuted && !error.may_have_executed());

        if has_indeterminate {
            prop_assert_eq!(err.class(), FailureClass::Indeterminate);
            prop_assert!(err.may_have_executed());
            prop_assert_eq!(expected_priority(&extract_submit_error(err)), 2);
        } else if all_not_executed {
            prop_assert_eq!(err.class(), FailureClass::NotExecuted);
            prop_assert!(!err.may_have_executed());
        } else {
            prop_assert_eq!(err.class(), FailureClass::Settled);
            prop_assert!(!err.may_have_executed());
        }
    }

    #[test]
    fn proptest_legacy_first_error_fails_on_generated_counterexamples(
        prefix in vec(arb_not_executed_error(), 1..=3),
        unknown in arb_indeterminate_error(),
        suffix in vec(arb_submit_error(), 0..=3),
    ) {
        let mut errors = prefix;
        errors.push(unknown);
        errors.extend(suffix);

        let entries: Vec<(String, Result<(), TaskSubmitError>, u8)> = errors
            .iter()
            .enumerate()
            .map(|(idx, error)| (format!("sub-{idx}"), Err(error.clone()), 0))
            .collect();
        let legacy_entries: Vec<(String, Result<(), TaskSubmitError>)> = entries
            .iter()
            .map(|(name, outcome, _)| (name.clone(), outcome.clone()))
            .collect();

        let (new_res, _) = run_submit_each_with_yields(&entries);
        let new_err = new_res.expect_err("new logic must fail");
        prop_assert_eq!(new_err.class(), FailureClass::Indeterminate);
        prop_assert!(new_err.may_have_executed());

        let legacy_err = legacy_select_first_error(&legacy_entries).expect_err("legacy must fail");
        prop_assert_eq!(legacy_err.class(), FailureClass::NotExecuted);
        prop_assert!(!legacy_err.may_have_executed());

        let pair_forward = vec![
            ("sub-0".to_owned(), Err(errors[0].clone())),
            ("sub-1".to_owned(), Err(errors[errors.len() - 1].clone())),
        ];
        if expected_priority(&errors[errors.len() - 1]) == 2 {
            let pair_reversed = vec![pair_forward[1].clone(), pair_forward[0].clone()];
            let fwd = legacy_select_first_error(&pair_forward).expect_err("forward");
            let rev = legacy_select_first_error(&pair_reversed).expect_err("reversed");
            prop_assert_ne!(fwd.class(), rev.class());
        }
    }
}
