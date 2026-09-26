use crate::metrics::EventMetrics;
use crate::{Bytes, EventOn, EventOnOutcome};
use futures_util::FutureExt;
use kxed_core::audit::{as_actor, Actor};
use kxed_core::{execution_origin, within_execution_origin, ExecutionOrigin};
use std::panic::AssertUnwindSafe;

#[doc(hidden)]
pub fn in_event_handler() -> bool {
    execution_origin() == ExecutionOrigin::EventHandler
}

pub(crate) async fn invoke_event_on(
    handler: &'static EventOn,
    payload: Bytes,
    metrics: &EventMetrics,
) {
    // 事件不携带发布者，handler 以内部操作者 `event` 运行。
    let invocation = within_execution_origin(ExecutionOrigin::EventHandler, async move {
        as_actor(Actor::event(), (handler.call)(payload)).await
    });
    match AssertUnwindSafe(invocation).catch_unwind().await {
        Ok(EventOnOutcome::Handled) => {}
        Ok(EventOnOutcome::DecodeRejected) => {
            metrics.record_decode_reject();
            tracing::warn!(
                category = "decode",
                status = "rejected",
                handler = "subscriber",
                protocol = "event",
                lifecycle = "decode",
                event_identity = handler.identity,
                "event subscriber rejected an invalid payload"
            );
        }
        Err(_) => {
            metrics.record_panic();
            tracing::error!(event_identity = handler.identity, "Event handler panicked");
        }
    }
}
