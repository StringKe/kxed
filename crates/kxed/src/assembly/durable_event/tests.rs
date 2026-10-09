use super::emit::{submit_each, submit_together, EmitDurableError};
use super::key::{idempotency_key, keyed_event_id, next_event_id};
use super::task::{deliver, DurableDeliveryError, DurableEventDelivery};
use kxed_task::IdempotencyKey;
use kxed_task::NormalTask;

fn record(handler: &str) -> DurableEventDelivery {
    DurableEventDelivery {
        identity: "tests::Missing".to_owned(),
        version: 1,
        handler: handler.to_owned(),
        payload: Vec::new(),
    }
}

#[tokio::test]
async fn a_record_whose_handler_is_gone_retries_for_another_version_to_take_it() {
    let app = kxed_core::AppCtx::new(kxed_core::plugin::AppState::default());
    let error = deliver(record("tests::renamed"), app, None)
        .await
        .expect_err("no durable handler carries this name");
    assert_eq!(
        error,
        DurableDeliveryError::HandlerMissing {
            handler: "tests::renamed".to_owned()
        }
    );
    assert!(DurableEventDelivery::should_retry(&error));
    assert!(!DurableEventDelivery::should_retry(
        &DurableDeliveryError::Settled("final".to_owned())
    ));
    assert!(DurableEventDelivery::should_retry(
        &DurableDeliveryError::Failed("transient".to_owned())
    ));
}

#[test]
fn emit_durable_errors_classify_and_map_with_their_code() {
    use crate::{AppErr, CallFailure, FailureClass, Reject, TaskSubmitError};
    use axum::http::StatusCode;

    let storage = EmitDurableError::DurableStorageRequired;
    assert_eq!(storage.class(), FailureClass::Settled);
    assert!(!storage.may_have_executed());
    let error = AppErr::from(storage);
    assert_eq!(error.status(), StatusCode::INTERNAL_SERVER_ERROR);
    assert_eq!(error.code(), Some("event_durable_storage_required"));

    let busy = EmitDurableError::Encode(Reject::Busy);
    assert_eq!(busy.class(), FailureClass::NotExecuted);
    assert_eq!(AppErr::from(busy).status(), StatusCode::SERVICE_UNAVAILABLE);

    let closed = EmitDurableError::Submit(TaskSubmitError::Closed);
    assert_eq!(closed.code(), CallFailure::code(&TaskSubmitError::Closed));
    assert_eq!(closed.class(), CallFailure::class(&TaskSubmitError::Closed));
}

fn two_subscribers() -> Vec<(DurableEventDelivery, kxed_task::TaskOptions)> {
    ["app::audit", "app::mail"]
        .into_iter()
        .map(|handler| (record(handler), kxed_task::TaskOptions::default()))
        .collect()
}

#[tokio::test]
async fn a_failure_after_an_admission_is_indeterminate_and_names_the_admitted() {
    use crate::{AppErr, CallFailure, FailureClass, TaskSubmitError};
    use axum::http::StatusCode;

    let mut calls = 0;
    let error = submit_each(two_subscribers(), |_, _| {
        calls += 1;
        std::future::ready(match calls {
            1 => Ok(()),
            _ => Err(TaskSubmitError::Closed),
        })
    })
    .await
    .expect_err("the second subscriber is not admitted");
    assert_eq!(error.class(), FailureClass::Indeterminate);
    assert!(error.may_have_executed() && !error.is_retryable());
    let EmitDurableError::PartiallyAdmitted {
        admitted,
        error: inner,
    } = &error
    else {
        panic!("expected PartiallyAdmitted, got {error:?}");
    };
    assert_eq!(admitted, &["app::audit".to_owned()]);
    assert_eq!(inner, &TaskSubmitError::Closed);
    let response = AppErr::from(error);
    assert_eq!(response.status(), StatusCode::GATEWAY_TIMEOUT);
    assert_eq!(response.code(), Some("event_partially_admitted"));
    assert_eq!(response.detail("admitted"), Some("app::audit"));
}

#[tokio::test]
async fn a_failure_before_any_admission_keeps_the_submit_class() {
    use crate::{CallFailure, FailureClass, TaskSubmitError};

    let mut calls = 0;
    let error = submit_each(two_subscribers(), |_, _| {
        calls += 1;
        std::future::ready(Err(TaskSubmitError::Closed))
    })
    .await
    .expect_err("no subscriber is admitted");
    assert_eq!(calls, 1);
    assert!(matches!(
        error,
        EmitDurableError::Submit(TaskSubmitError::Closed)
    ));
    assert_eq!(error.class(), FailureClass::NotExecuted);

    let mut admitted = 0;
    submit_each(two_subscribers(), |_, _| {
        admitted += 1;
        std::future::ready(Ok(()))
    })
    .await
    .expect("every subscriber is admitted");
    assert_eq!(admitted, 2);
}

/// 事务内的接纳随回滚撤销，后面失败时不报 `PartiallyAdmitted`，保留可重发的分类。
#[tokio::test]
async fn a_failure_inside_the_transaction_keeps_the_submit_class() {
    use crate::{CallFailure, FailureClass, TaskSubmitError};

    let mut calls = 0;
    let error = submit_together(two_subscribers(), |_, _| {
        calls += 1;
        std::future::ready(match calls {
            1 => Ok(()),
            _ => Err(TaskSubmitError::Closed),
        })
    })
    .await
    .expect_err("the second subscriber is not admitted");
    assert_eq!(calls, 2);
    assert!(matches!(
        error,
        EmitDurableError::Submit(TaskSubmitError::Closed)
    ));
    assert_eq!(error.class(), FailureClass::NotExecuted);

    let unsupported = submit_together(two_subscribers(), |_, _| {
        std::future::ready(Err::<(), _>(TaskSubmitError::TransactionUnsupported))
    })
    .await
    .expect_err("the store cannot join the transaction");
    assert!(matches!(
        unsupported,
        EmitDurableError::TransactionUnsupported
    ));
}

/// 记录按 postcard 编码长度判定：上限取 Task 输入上限与 `tasks.ready.bytes` 中较小的一个。
#[test]
fn a_delivery_record_fits_by_its_encoded_length() {
    use super::task::input_limit;
    use kxed_task::{TaskSpec, MAX_TASK_INPUT_BYTES};

    assert_eq!(
        DurableEventDelivery::MAX_ENCODED_INPUT_BYTES,
        MAX_TASK_INPUT_BYTES
    );
    assert_eq!(input_limit(usize::MAX), MAX_TASK_INPUT_BYTES);
    let mut full = record("app::mail");
    let encoded = postcard::to_allocvec(&full).unwrap().len();
    assert!(full.fits(encoded) && !full.fits(encoded - 1));
    full.payload = vec![0; MAX_TASK_INPUT_BYTES];
    assert!(!full.fits(input_limit(usize::MAX)));
    assert!(!record("app::mail").fits(input_limit(4)));
}

#[test]
fn the_idempotency_key_is_fixed_per_event_and_handler() {
    let (first, second) = (next_event_id(), next_event_id());
    assert_ne!(first, second);
    let key = idempotency_key(&first, "app::audit");
    assert_eq!(key, idempotency_key(&first, "app::audit"));
    assert_eq!(key.len(), 64);
    assert_ne!(key, idempotency_key(&first, "app::mail"));
    assert_ne!(key, idempotency_key(&second, "app::audit"));
}

#[test]
fn a_caller_key_fixes_the_event_id_within_one_event_type() {
    let order = IdempotencyKey::new("order-42").expect("key");
    let again = keyed_event_id("app::OrderPaid", &order);
    assert_eq!(again, keyed_event_id("app::OrderPaid", &order));
    assert_ne!(again, keyed_event_id("app::OrderShipped", &order));
    let other = IdempotencyKey::new("order-43").expect("key");
    assert_ne!(again, keyed_event_id("app::OrderPaid", &other));
}
