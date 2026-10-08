use crate::log_gate::RejectLog;
use crate::metrics::EventMetrics;
use crate::{Bytes, EventOn, EventOnOutcome, OnDelivery};
use kxed_core::audit::{as_actor, Actor};
use kxed_core::{
    catch_handler_panic, execution_origin, retry_class, within_execution_origin, AppCtx,
    CallFailure, ExecutionOrigin,
};

#[doc(hidden)]
pub fn in_event_handler() -> bool {
    execution_origin() == ExecutionOrigin::EventHandler
}

/// 只有每进程订阅会把一次 emit 放大成 N 次执行，Task 接纳闸门只罩住它；durable 只执行一次，可以派生 Task。
/// once 沿用发布方的来源：每进程订阅里的 emit 本身已放大 N 次，它触发的 once 也要留在闸门内。
fn origin_of(delivery: OnDelivery, publisher: ExecutionOrigin) -> ExecutionOrigin {
    match delivery {
        OnDelivery::EachProcess => ExecutionOrigin::EventHandler,
        OnDelivery::Once => publisher,
        OnDelivery::Durable => ExecutionOrigin::Application,
    }
}

/// 把 `#[on(E, durable)]` 返回类型缺 `CallFailure` 的报错落到这里的自定义信息上，不让用户看到内部方法名。
#[doc(hidden)]
#[diagnostic::on_unimplemented(
    message = "`{Self}` has no failure class, so `#[on(E, durable)]` cannot decide whether to retry it",
    label = "the error of a durable subscriber must implement `CallFailure`",
    note = "add `#[derive(kxed::CallFailure)]` to the error enum to declare code and class per variant, or return `AppErr`"
)]
pub trait DurableError: CallFailure + 'static {}

#[diagnostic::do_not_recommend]
impl<E: CallFailure + 'static> DurableError for E {}

impl EventOnOutcome {
    /// durable 订阅的 `Err` 必须带 `CallFailure` 分类：持久重试要分清结局已定与可以重发。
    #[doc(hidden)]
    pub fn durable_failure<E: DurableError>(error: &E) -> Self {
        Self::Failed {
            message: error.to_string(),
            class: Some(retry_class(error)),
        }
    }
}

/// durable 投递由 Task 执行：panic 与重试交给 Task 的失败分类，这里只给出执行来源与操作者。
#[doc(hidden)]
pub async fn invoke_durable(
    handler: &'static EventOn,
    payload: Bytes,
    app: AppCtx,
) -> EventOnOutcome {
    let origin = origin_of(handler.delivery, ExecutionOrigin::Application);
    within_execution_origin(origin, async move {
        as_actor(Actor::event(), (handler.call)(payload, &app)).await
    })
    .await
}

pub(crate) async fn invoke_event_on(
    handler: &'static EventOn,
    (payload, publisher): (Bytes, ExecutionOrigin),
    app: AppCtx,
    metrics: &EventMetrics,
) {
    // 事件不携带发布者，handler 以内部操作者 `event` 运行。
    let origin = origin_of(handler.delivery, publisher);
    let invocation = within_execution_origin(origin, async move {
        as_actor(Actor::event(), (handler.call)(payload, &app)).await
    });
    match catch_handler_panic("event", invocation).await {
        Ok(EventOnOutcome::Handled) => {}
        Ok(EventOnOutcome::Failed { message, .. }) => {
            if let Some(suppressed) = metrics.admit_reject_log(handler.identity, RejectLog::Failed)
            {
                tracing::warn!(
                    event_identity = handler.identity,
                    handler = handler.handler,
                    error = %message,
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
