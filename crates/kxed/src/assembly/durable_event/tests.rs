use super::emit::{idempotency_key, next_event_id};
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
fn the_idempotency_key_is_fixed_per_event_and_handler() {
    let (first, second) = (next_event_id(), next_event_id());
    assert_ne!(first, second);
    let key = idempotency_key(&first, "app::audit");
    assert_eq!(key, idempotency_key(&first, "app::audit"));
    assert_eq!(key.len(), 64);
    assert_ne!(key, idempotency_key(&first, "app::mail"));
    assert_ne!(key, idempotency_key(&second, "app::audit"));
}
