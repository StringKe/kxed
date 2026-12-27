use super::error::{EmitError, submit_error};
use super::key::{idempotency_key, keyed_event_id, next_event_id};
use super::task::{AFTER_COMMIT, DurableEventDelivery, input_limit};
use crate::event::context::{DEFAULT_MAX_EVENT_HOPS, current_event_hop_depth};
use crate::event::{
    Bytes, Event, EventService, RuntimeEventEmitter, durable_subscribers, encode_event,
};
use crate::fabric::Reject;
use crate::task::storage::{TaskStoreError, TaskStoreLocality, TaskStoreScope};
use crate::task::{AppCtxTasks as _, IdempotencyKey, TaskService, TaskSubmitError};
use futures_util::stream::{FuturesUnordered, StreamExt};
use kxed_core::{AppCtx, CallFailure as _, ExecutionOrigin, FailureClass, execution_origin};
use std::future::Future;

/// 每条投递记录与它的幂等键；键由事件 id 与订阅者名派生，同时是订阅者看到的投递键。
pub type Prepared = Vec<(DurableEventDelivery, String)>;

/// 一次发布：要接纳的投递记录，加上不带 `.within` 时随后投给其余订阅者的同一份 payload。
pub(crate) struct Publication {
    pub(crate) identity: &'static str,
    pub(crate) payload: Bytes,
    pub(crate) deliveries: Prepared,
}

#[cfg(any(test, feature = "testing"))]
#[cfg_attr(not(feature = "testing"), allow(dead_code))]
pub fn prepare<E: Event>(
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
    let max_hops = app
        .state::<RuntimeEventEmitter>()
        .map_or(DEFAULT_MAX_EVENT_HOPS, |emitter| emitter.max_hops());
    let depth = current_event_hop_depth();
    if depth >= max_hops {
        return Err(EmitError::MaxHopsExceeded {
            event: E::NAME,
            depth,
            limit: max_hops,
        });
    }
    let payload = encode_event(event, crate::fabric::MAX_PAYLOAD).map_err(EmitError::Encode)?;
    publication_encoded(app, E::NAME, payload, key, within, max_hops)
}

/// 已编码事件载荷的统一准备入口：由 `AppCtxEvent::emit` 与 `RuntimeEventEmitter` 共用。
pub(crate) fn publication_encoded(
    app: &AppCtx,
    name: &'static str,
    payload: Bytes,
    key: Option<&IdempotencyKey>,
    within: bool,
    max_hops: u8,
) -> Result<Publication, EmitError> {
    if execution_origin() == ExecutionOrigin::EventHandler {
        return Err(EmitError::Submit(TaskSubmitError::ForbiddenOrigin));
    }
    let depth = current_event_hop_depth();
    if depth >= max_hops {
        return Err(EmitError::MaxHopsExceeded {
            event: name,
            depth,
            limit: max_hops,
        });
    }
    let subscribers = durable_subscribers(name);
    if subscribers.is_empty() && !within {
        return Ok(Publication {
            identity: name,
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
    let event_id = key.map_or_else(next_event_id, |key| keyed_event_id(name, key));
    let handlers = subscribers
        .iter()
        .map(|handler| handler.handler)
        .chain(within.then_some(AFTER_COMMIT));
    let deliveries: Prepared = handlers
        .map(|handler| {
            let task = DurableEventDelivery {
                event: name.to_owned(),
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
        identity: name,
        payload,
        deliveries,
    })
}

/// 其余订阅者是 at-most-once：durable 记录已接纳时它们被拒收只计入 Event 指标，返回错误会让调用方重发、不带 key 的 durable 订阅者再执行一次；没有 durable 订阅者时拒收原样返回 `Emit(Reject)`。
/// 命令进程以 `Closed` 拒绝执行缺省与 `every_process` 订阅者：与 durable 混合订阅时写一条 warn，运维看得到哪些没有执行。
pub(crate) fn emit_plain(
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

/// 各订阅者的记录一次写入：SQL 存储在 group commit 批次的一个 savepoint 里、Redis 存储在一次脚本里接纳，全成或全不成，失败时没有记录被接纳，所以不会出现 `PartiallyAdmitted`；`CommitUnknown` 后用同一个 key 重发收敛到同一批记录。
/// 存储没有整批接纳（自定义 `TaskStore` 缺省不支持）时退回 [`submit_each`] 的逐条并发接纳。
pub(crate) async fn submit_batch(app: &AppCtx, deliveries: Prepared) -> Result<(), EmitError> {
    let service = app
        .state::<TaskService>()
        .ok_or(EmitError::Submit(TaskSubmitError::Closed))?;
    let mut keyed = Vec::with_capacity(deliveries.len());
    for (task, key) in &deliveries {
        let key = IdempotencyKey::new(key.as_str())
            .map_err(|error| EmitError::Submit(TaskSubmitError::from(error)))?;
        keyed.push((task.clone(), key));
    }
    match service.submit_keyed(keyed).await {
        Ok(_) => Ok(()),
        Err(TaskSubmitError::Storage(TaskStoreError::UnsupportedBackend)) => {
            submit_each(deliveries, |task, key| async move {
                app.submit(task).key(key).await.map(drop)
            })
            .await
        }
        Err(error) => Err(submit_error(error)),
    }
}

/// 同一次发布并发接纳的记录数上限；SQL 存储的 group commit 把同时到达的写入合成一批，逐条 `.await` 则每条各占一轮提交。
const MAX_IN_FLIGHT: usize = 8;

/// 各订阅者的记录分别提交，不在同一事务里：任何一条失败都不撤销已接纳的。
/// 记录并发提交，首条失败后停止派发尚未启动的记录并等待在途提交收尾：`admitted` 按订阅顺序列出全部明确接纳者，
/// 失败按严重度优先保留可能已执行（如 `CommitUnknown`）的错误，其次保留已定终局（`Settled`）错误，全部明确拒收时才返回 `NotExecuted`。
pub async fn submit_each<F, Fut>(deliveries: Prepared, mut submit: F) -> Result<(), EmitError>
where
    F: FnMut(DurableEventDelivery, String) -> Fut,
    Fut: Future<Output = Result<(), TaskSubmitError>>,
{
    let mut pending = deliveries.into_iter().enumerate();
    let mut running = FuturesUnordered::new();
    let mut settled = Vec::new();
    let mut failed = false;
    loop {
        while !failed && running.len() < MAX_IN_FLIGHT {
            let Some((index, (task, key))) = pending.next() else {
                break;
            };
            let handler = task.handler.clone();
            let call = submit(task, key);
            running.push(async move { (index, handler, call.await) });
        }
        let Some(done) = running.next().await else {
            break;
        };
        failed |= done.2.is_err();
        settled.push(done);
    }
    settled.sort_by_key(|(index, ..)| *index);
    let mut admitted = Vec::new();
    let mut selected_failure: Option<TaskSubmitError> = None;
    for (_, handler, outcome) in settled {
        match outcome {
            Ok(()) => admitted.push(handler),
            Err(error) => {
                let replace = selected_failure
                    .as_ref()
                    .is_none_or(|current| failure_priority(&error) > failure_priority(current));
                if replace {
                    selected_failure = Some(error);
                }
            }
        }
    }
    match selected_failure.map(submit_error) {
        None => Ok(()),
        Some(EmitError::Submit(error)) if !admitted.is_empty() => {
            Err(EmitError::PartiallyAdmitted { admitted, error })
        }
        Some(error) => Err(error),
    }
}

fn failure_priority(error: &TaskSubmitError) -> u8 {
    if error.may_have_executed() || error.class() == FailureClass::Indeterminate {
        2
    } else if error.class() == FailureClass::Settled {
        1
    } else {
        0
    }
}

/// 全部记录在调用方同一事务里：任何一条失败都随事务回滚撤销前面的接纳，错误保留单条 `Submit` 的分类。
#[cfg(any(test, feature = "testing", feature = "task-sql"))]
#[cfg_attr(not(any(feature = "testing", feature = "task-sql")), allow(dead_code))]
pub async fn submit_together<F, Fut, R>(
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
