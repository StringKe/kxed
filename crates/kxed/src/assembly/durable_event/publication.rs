use super::error::{submit_error, EmitError};
use super::key::{idempotency_key, keyed_event_id, next_event_id};
use super::task::{input_limit, DurableEventDelivery, AFTER_COMMIT};
use crate::AppCtx;
use kxed_core::{execution_origin, ExecutionOrigin};
use kxed_event::{durable_subscribers, encode_event, Bytes, Event, EventService};
use kxed_fabric::Reject;
use kxed_task::storage::{TaskStoreLocality, TaskStoreScope};
use kxed_task::{IdempotencyKey, TaskService, TaskSubmitError};
use std::future::Future;

/// 每条投递记录与它的幂等键；键由事件 id 与订阅者名派生，同时是订阅者看到的投递键。
pub(super) type Prepared = Vec<(DurableEventDelivery, String)>;

/// 一次发布：要接纳的投递记录，加上不带 `.within` 时随后投给其余订阅者的同一份 payload。
pub(super) struct Publication {
    pub(super) identity: &'static str,
    pub(super) payload: Bytes,
    pub(super) deliveries: Prepared,
}

#[cfg(test)]
pub(super) fn prepare<E: Event>(
    app: &AppCtx,
    event: &E,
    key: Option<&IdempotencyKey>,
) -> Result<Prepared, EmitError> {
    publication(app, event, key, false).map(|publication| publication.deliveries)
}

/// 带 `.within` 时另加一条 `AFTER_COMMIT` 记录，缺省与 `every_process` 订阅者随事务提交后才派发；
/// 不带 `.within` 且没有 durable 订阅者时不要求 Task 存储，也不碰 `TaskService`。
/// `every_process` 订阅里一律拒绝发布，与事件有没有 durable 订阅者无关：否则别的模块加一个订阅者就让这里从正常变成失败。
pub(super) fn publication<E: Event>(
    app: &AppCtx,
    event: &E,
    key: Option<&IdempotencyKey>,
    within: bool,
) -> Result<Publication, EmitError> {
    if execution_origin() == ExecutionOrigin::EventHandler {
        return Err(EmitError::Submit(TaskSubmitError::ForbiddenOrigin));
    }
    let payload = encode_event(event, kxed_fabric::MAX_PAYLOAD).map_err(EmitError::Encode)?;
    let subscribers = durable_subscribers(E::NAME);
    if subscribers.is_empty() && !within {
        return Ok(Publication {
            identity: E::NAME,
            payload,
            deliveries: Vec::new(),
        });
    }
    let service = app
        .state::<TaskService>()
        .ok_or(EmitError::Submit(TaskSubmitError::Closed))?;
    let stored = app
        .state::<TaskStoreScope>()
        .is_some_and(|scope| scope.locality() != TaskStoreLocality::Memory);
    match (stored, within) {
        (false, true) => return Err(EmitError::TransactionUnsupported),
        (false, false) => return Err(EmitError::DurableStorageRequired),
        (true, _) => {}
    }
    let event_id = key.map_or_else(next_event_id, |key| keyed_event_id(E::NAME, key));
    let handlers = subscribers
        .iter()
        .map(|handler| handler.handler)
        .chain(within.then_some(AFTER_COMMIT));
    let deliveries: Prepared = handlers
        .map(|handler| {
            let task = DurableEventDelivery {
                event: E::NAME.to_owned(),
                handler: handler.to_owned(),
                payload: payload.clone(),
            };
            (task, idempotency_key(&event_id, handler))
        })
        .collect();
    let limit = input_limit(service.settings().ready_bytes);
    if deliveries.iter().any(|(task, _)| !task.fits(limit)) {
        return Err(EmitError::Encode(Reject::TooLarge));
    }
    Ok(Publication {
        identity: E::NAME,
        payload,
        deliveries,
    })
}

/// 其余订阅者是 at-most-once：durable 记录已接纳时它们被拒收只计入 Event 指标，返回错误会让调用方重发、
/// 不带 key 的 durable 订阅者再执行一次；没有 durable 订阅者时拒收原样返回 `Emit(Reject)`。
/// 命令进程以 `Closed` 拒绝执行缺省与 `every_process` 订阅者：与 durable 混合订阅时写一条 warn，运维看得到哪些没有执行。
pub(super) fn emit_plain(
    app: &AppCtx,
    identity: &'static str,
    payload: Bytes,
    durable: bool,
) -> Result<(), EmitError> {
    let service = app.state::<EventService>();
    let outcome = service
        .as_deref()
        .ok_or(Reject::Closed)
        .and_then(|service| service.emit_beside_durable(identity, payload));
    match outcome {
        Err(reject) if durable => {
            let closed = matches!(reject, Reject::Closed);
            if closed && service.is_some_and(|service| service.is_in_command_process()) {
                tracing::warn!(
                    event_name = identity,
                    "a command process ran only the durable subscribers of this event: it is not part of the cluster, so the default and every_process subscribers were skipped; emit with .within(..) to have a serving process run them after the commit"
                );
            } else {
                tracing::debug!(
                    event_name = identity,
                    reject = reject.code(),
                    "non-durable subscribers did not accept the event"
                );
            }
            Ok(())
        }
        outcome => outcome.map_err(EmitError::Emit),
    }
}

/// 各订阅者的记录分别提交，不在同一事务里：后面的失败不撤销前面的接纳。
pub(super) async fn submit_each<F, Fut>(
    deliveries: Prepared,
    mut submit: F,
) -> Result<(), EmitError>
where
    F: FnMut(DurableEventDelivery, String) -> Fut,
    Fut: Future<Output = Result<(), TaskSubmitError>>,
{
    let mut admitted = Vec::new();
    for (task, key) in deliveries {
        let handler = task.handler.clone();
        if let Err(error) = submit(task, key).await {
            return Err(match submit_error(error) {
                EmitError::Submit(error) if !admitted.is_empty() => {
                    EmitError::PartiallyAdmitted { admitted, error }
                }
                error => error,
            });
        }
        admitted.push(handler);
    }
    Ok(())
}

/// 全部记录在调用方同一事务里：任何一条失败都随事务回滚撤销前面的接纳，错误保留单条 `Submit` 的分类。
pub(super) async fn submit_together<F, Fut, R>(
    deliveries: Prepared,
    mut submit: F,
) -> Result<(), EmitError>
where
    F: FnMut(DurableEventDelivery, String) -> Fut,
    Fut: Future<Output = Result<R, TaskSubmitError>>,
{
    for (task, key) in deliveries {
        submit(task, key).await.map_err(submit_error)?;
    }
    Ok(())
}
