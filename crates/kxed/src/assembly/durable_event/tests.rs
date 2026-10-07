use super::emit::{idempotency_key, next_event_id, EmitDurableError};
use super::task::{deliver, DurableDeliveryError, DurableEventDelivery};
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
async fn a_record_whose_handler_is_gone_fails_without_retrying() {
    let app = kxed_core::AppCtx::new(kxed_core::plugin::AppState::default());
    let error = deliver(record("tests::renamed"), app)
        .await
        .expect_err("no durable handler carries this name");
    assert_eq!(
        error,
        DurableDeliveryError::HandlerMissing {
            handler: "tests::renamed".to_owned()
        }
    );
    assert!(!DurableEventDelivery::is_retryable(&error));
    assert!(DurableEventDelivery::is_retryable(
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
