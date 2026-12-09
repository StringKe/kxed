//! 带 `.within` 的发布在提交后执行的那条记录：派发不了时确定没有执行，按退避重试，不会被当成某个 durable 订阅者。

use kxed_runtime::event::durable::testing_support::{
    deliver, DurableDeliveryError, DurableEventDelivery, AFTER_COMMIT,
};
use crate::{event, CallFailure};
use kxed_core::FailureClass;

#[event]
struct Committed {
    n: u64,
}

async fn not_accepted(event: &str) -> DurableDeliveryError {
    let payload =
        kxed_runtime::event::encode_event(&Committed { n: 1 }, kxed_runtime::fabric::MAX_PAYLOAD)
            .expect("encode");
    let record = DurableEventDelivery {
        event: event.to_owned(),
        handler: AFTER_COMMIT.to_owned(),
        payload,
    };
    let app = kxed_core::AppCtx::new(kxed_core::plugin::AppState::default());
    deliver(record, app, None)
        .await
        .expect_err("nothing can accept the committed event")
}

#[tokio::test]
async fn an_undeclared_committed_event_is_retried_as_not_executed() {
    let error = not_accepted("Unknown").await;
    let DurableDeliveryError::NotAccepted { event, reason } = &error else {
        panic!("expected NotAccepted, got {error:?}");
    };
    assert_eq!(event, "Unknown");
    assert!(reason.contains("not declared"), "{reason}");
    assert_eq!(error.code(), "event_committed_not_executed");
    assert_eq!(error.class(), FailureClass::NotExecuted);
    let policy = <DurableEventDelivery as kxed_runtime::task::TaskSpec>::RETRY;
    assert!(error.class().can_retry(policy.is_idempotent()));
}

#[tokio::test]
async fn a_committed_event_without_an_event_service_is_retried() {
    let name = <Committed as kxed_runtime::event::Event>::NAME;
    let error = not_accepted(name).await;
    assert!(
        matches!(&error, DurableDeliveryError::NotAccepted { event, .. } if event == name),
        "{error:?}"
    );
    assert_eq!(error.class(), FailureClass::NotExecuted);
}
