use crate::event::metrics::EventMetrics;
use crate::event::metrics::RejectLog;
use crate::event::{
    Bytes, DeliveryTask, EventOn, EventOnOutcome, EventPropagation, OnDelivery,
    current_event_propagation, within_event_propagation,
};
use kxed_core::audit::{Actor, within_actor};
use kxed_core::{
    AppCtx, CallFailure, ExecutionOrigin, catch_handler_panic, execution_origin,
    within_execution_origin,
};

#[doc(hidden)]
pub fn is_in_event_handler() -> bool {
    execution_origin() == ExecutionOrigin::EventHandler
}

/// 只有 `every_process` 会把一次 emit 放大成 N 次执行，Task 接纳闸门只罩住它；durable 只执行一次，可以派生 Task。
/// once 沿用发布方的来源：`every_process` 订阅里的 emit 本身已放大 N 次，它触发的 once 也要留在闸门内。
fn origin_of(delivery: OnDelivery, publisher: ExecutionOrigin) -> ExecutionOrigin {
    match delivery {
        OnDelivery::EveryProcess => ExecutionOrigin::EventHandler,
        OnDelivery::Once => publisher,
        OnDelivery::Durable => ExecutionOrigin::Application,
    }
}

impl EventOnOutcome {
    /// durable 订阅的 `Err` 必须带 `CallFailure` 分类：持久重试要分清结局已定与可以重发。
    /// 参数取 trait object，缺实现时报错只是到公开 trait `CallFailure` 的转换失败，不出现本函数的约束。
    #[doc(hidden)]
    pub fn durable_failure(error: &dyn CallFailure) -> Self {
        Self::Failed {
            message: error.to_string(),
            class: Some(error.class()),
        }
    }
}

/// durable 投递由 Task 执行：panic 与重试交给 Task 的失败分类，这里只给出执行来源与操作者。
#[doc(hidden)]
pub async fn invoke_durable(
    handler: &'static EventOn,
    payload: Bytes,
    app: AppCtx,
    task: Option<&DeliveryTask>,
) -> EventOnOutcome {
    let origin = origin_of(handler.delivery, ExecutionOrigin::Application);
    let propagation = current_event_propagation().next_hop(handler.event);
    let outcome = within_event_propagation(
        propagation,
        within_execution_origin(origin, async move {
            within_actor(Actor::event(), (handler.call)(payload, &app, task)).await
        }),
    )
    .await;
    crate::event::fanout::report_failure(handler, &outcome);
    outcome
}

pub(crate) async fn invoke_event_on(
    handler: &'static EventOn,
    (payload, publisher, propagation): (Bytes, ExecutionOrigin, EventPropagation),
    app: AppCtx,
    metrics: &EventMetrics,
) {
    // 事件不携带发布者，handler 以内部操作者 `event` 运行。
    let origin = origin_of(handler.delivery, publisher);
    let invocation = within_event_propagation(
        propagation,
        within_execution_origin(origin, async move {
            within_actor(Actor::event(), (handler.call)(payload, &app, None)).await
        }),
    );
    let outcome = catch_handler_panic(("event", handler.handler), invocation).await;
    if let Ok(outcome) = &outcome {
        crate::event::fanout::report_failure(handler, outcome);
    }
    match outcome {
        Ok(EventOnOutcome::Handled) => {}
        Ok(EventOnOutcome::Failed { message, .. }) => {
            if let Some(suppressed) = metrics.admit_reject_log(handler.event, RejectLog::Failed) {
                tracing::error!(
                    event_name = handler.event,
                    handler = handler.handler,
                    error = %message,
                    suppressed,
                    "event subscriber returned an error"
                );
            }
        }
        Ok(EventOnOutcome::DecodeRejected) => {
            metrics.record_decode_reject();
            if let Some(suppressed) = metrics.admit_reject_log(handler.event, RejectLog::Decode) {
                tracing::warn!(
                    category = "decode",
                    status = "rejected",
                    handler = "subscriber",
                    protocol = "event",
                    lifecycle = "decode",
                    event_name = handler.event,
                    suppressed,
                    "event subscriber rejected an invalid payload"
                );
            }
        }
        Err(panic) => {
            metrics.record_panic();
            tracing::error!(
                event_name = handler.event,
                location = panic.location.as_deref(),
                "Event handler panicked"
            );
        }
    }
}
