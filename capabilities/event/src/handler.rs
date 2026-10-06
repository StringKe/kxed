use crate::log_gate::RejectLog;
use crate::metrics::EventMetrics;
use crate::{Bytes, EventOn, EventOnOutcome};
use kxed_core::audit::{as_actor, Actor};
use kxed_core::{
    catch_handler_panic, execution_origin, within_execution_origin, AppCtx, ExecutionOrigin,
};

#[doc(hidden)]
pub fn in_event_handler() -> bool {
    execution_origin() == ExecutionOrigin::EventHandler
}

/// durable 投递由 Task 执行：panic 与重试交给 Task 的失败分类，这里只给出与普通订阅相同的执行来源与操作者。
#[doc(hidden)]
pub async fn invoke_durable(
    handler: &'static EventOn,
    payload: Bytes,
    app: AppCtx,
) -> EventOnOutcome {
    within_execution_origin(ExecutionOrigin::EventHandler, async move {
        as_actor(Actor::event(), (handler.call)(payload, &app)).await
    })
    .await
}

pub(crate) async fn invoke_event_on(
    handler: &'static EventOn,
    payload: Bytes,
    app: AppCtx,
    metrics: &EventMetrics,
) {
    // 事件不携带发布者，handler 以内部操作者 `event` 运行。
    let invocation = within_execution_origin(ExecutionOrigin::EventHandler, async move {
        as_actor(Actor::event(), (handler.call)(payload, &app)).await
    });
    match catch_handler_panic("event", invocation).await {
        Ok(EventOnOutcome::Handled) => {}
        Ok(EventOnOutcome::Failed(error)) => {
            if let Some(suppressed) = metrics.admit_reject_log(handler.identity, RejectLog::Failed)
            {
                tracing::warn!(
                    event_identity = handler.identity,
                    handler = handler.handler,
                    error = %error,
                    suppressed,
                    "event subscriber returned an error"
                );
            }
        }
        Ok(EventOnOutcome::DecodeRejected) => {
            metrics.record_decode_reject();
            if let Some(suppressed) = metrics.admit_reject_log(handler.identity, RejectLog::Decode)
            {
                tracing::warn!(
                    category = "decode",
                    status = "rejected",
                    handler = "subscriber",
                    protocol = "event",
                    lifecycle = "decode",
                    event_identity = handler.identity,
                    suppressed,
                    "event subscriber rejected an invalid payload"
                );
            }
        }
        Err(panic) => {
            metrics.record_panic();
            tracing::error!(
                event_identity = handler.identity,
                location = panic.location.as_deref(),
                "Event handler panicked"
            );
        }
    }
}
