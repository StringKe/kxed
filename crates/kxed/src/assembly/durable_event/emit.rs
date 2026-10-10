use super::error::{submit_error, EmitDurableError};
use super::key::{idempotency_key, keyed_event_id, next_event_id};
use super::task::{input_limit, DurableEventDelivery};
use crate::AppCtx;
use kxed_event::{durable_subscribers, payload_bytes, Bytes, Event, EventService};
use kxed_fabric::Reject;
use kxed_task::storage::{TaskStoreLocality, TaskStoreScope};
use kxed_task::{AppCtxTasks as _, IdempotencyKey, TaskService, TaskSubmitError};
use std::future::{Future, IntoFuture};
use std::pin::Pin;

/// 一次发布投递全部订阅者：每个 `#[on(E, durable)]` 订阅者各接纳一条持久 Task，进程崩溃、重启或换进程执行都不丢，
/// `Settled` 的失败直接进死信，其余按退避重试；缺省与 `every_process` 订阅者随后按普通 `emit` 投递。
/// 普通 `emit` 不执行 durable 订阅者。
pub trait AppCtxDurableEvents {
    /// `ctx.emit_durable(event).await?` 立即接纳；`.key(..)` 与 `.within(..)` 见 [`EmitDurable`]。
    fn emit_durable<E: Event>(&self, event: E) -> EmitDurable<'_, E>;
}

impl<X: AsRef<AppCtx> + ?Sized> AppCtxDurableEvents for X {
    fn emit_durable<E: Event>(&self, event: E) -> EmitDurable<'_, E> {
        EmitDurable {
            app: self.as_ref(),
            event,
            key: None,
            transaction: None,
            prepare: publication::<E>,
        }
    }
}

type Prepare<E> = fn(&AppCtx, &E, Option<&IdempotencyKey>) -> Result<Publication, EmitDurableError>;

/// `ctx.emit_durable(event)` 返回的发布 builder，`.await` 才真正接纳。订阅者逐条接纳，前面已接纳、后面失败时返回 `PartiallyAdmitted`。
#[must_use = "a durable event is admitted only when the EmitDurable builder is awaited"]
pub struct EmitDurable<'a, E> {
    app: &'a AppCtx,
    event: E,
    key: Option<String>,
    transaction: Option<&'a sea_orm::DatabaseTransaction>,
    prepare: Prepare<E>,
}

impl<'a, E> EmitDurable<'a, E> {
    /// 事件的稳定 key（如订单号）：Task 存储保留期内同一事件类型、同一 key、同一内容的重发不再投递已接纳的 durable 订阅者，
    /// 缺省与 `every_process` 订阅者每次 `.await` 都会执行；同一 key 换了内容返回 `Submit(IdempotencyConflict)`。
    /// `CommitUnknown` 与 `PartiallyAdmitted` 后照原样重发即可。不带 key 时每次调用都是一个新事件，键在 `.await` 时判定。
    pub fn key(mut self, key: impl Into<String>) -> Self {
        self.key = Some(key.into());
        self
    }

    /// 键可有可无时用：`None` 等于不设键，链式写法不必拆开。
    pub fn maybe_key(mut self, key: Option<impl Into<String>>) -> Self {
        self.key = key.map(Into::into);
        self
    }

    /// 在调用方的 sea-orm 事务里接纳，事务须开在 Task 存储所在的数据库上：返回错误时调用方回滚（`?` 丢弃事务即回滚），
    /// 已接纳的记录随之撤销；其余订阅者在 `.await` 时派发，不随事务回滚。只收事务是为了让这条错误分类成立。
    pub fn within<'c>(self, transaction: &'c sea_orm::DatabaseTransaction) -> EmitDurable<'c, E>
    where
        'a: 'c,
    {
        EmitDurable {
            app: self.app,
            event: self.event,
            key: self.key,
            transaction: Some(transaction),
            prepare: self.prepare,
        }
    }
}

/// 不约束 `E: Event`：约束只写在 `emit_durable` 上，缺 `#[event]` 时报错落在发布处。
/// 事件在返回 future 之前同步编码，future 不持有事件。
impl<'a, E> IntoFuture for EmitDurable<'a, E> {
    type Output = Result<(), EmitDurableError>;
    type IntoFuture = Pin<Box<dyn Future<Output = Self::Output> + Send + 'a>>;

    fn into_future(self) -> Self::IntoFuture {
        let key = match self.key.map(IdempotencyKey::new).transpose() {
            Ok(key) => key,
            Err(error) => {
                let error = EmitDurableError::Submit(TaskSubmitError::from(error));
                return Box::pin(std::future::ready(Err(error)));
            }
        };
        let prepared = (self.prepare)(self.app, &self.event, key.as_ref());
        let app = self.app;
        match self.transaction {
            None => Box::pin(async move {
                let Publication {
                    identity,
                    payload,
                    deliveries,
                } = prepared?;
                let durable = !deliveries.is_empty();
                submit_each(deliveries, |task, key| async move {
                    app.submit(task).key(key).await.map(drop)
                })
                .await?;
                emit_plain(app, identity, payload, durable)
            }),
            Some(transaction) => Box::pin(async move {
                let Publication {
                    identity,
                    payload,
                    deliveries,
                } = prepared?;
                let durable = !deliveries.is_empty();
                submit_together(deliveries, |task, key| {
                    app.submit(task).key(key).within(transaction).into_future()
                })
                .await?;
                emit_plain(app, identity, payload, durable)
            }),
        }
    }
}

/// 每条投递记录与它的幂等键；键由事件 id 与订阅者名派生，同时是订阅者看到的投递键。
pub(super) type Prepared = Vec<(DurableEventDelivery, String)>;

/// 一次发布：durable 订阅者的投递记录，加上随后投给其余订阅者的同一份 payload。
struct Publication {
    identity: &'static str,
    payload: Bytes,
    deliveries: Prepared,
}

#[cfg(test)]
pub(super) fn prepare<E: Event>(
    app: &AppCtx,
    event: &E,
    key: Option<&IdempotencyKey>,
) -> Result<Prepared, EmitDurableError> {
    publication(app, event, key).map(|publication| publication.deliveries)
}

/// 没有 durable 订阅者时不要求 Task 存储：这时 `emit_durable` 等于一次普通 `emit`。
fn publication<E: Event>(
    app: &AppCtx,
    event: &E,
    key: Option<&IdempotencyKey>,
) -> Result<Publication, EmitDurableError> {
    let payload = payload_bytes(event).map_err(EmitDurableError::Encode)?;
    let subscribers = durable_subscribers(E::NAME);
    if subscribers.is_empty() {
        return Ok(Publication {
            identity: E::NAME,
            payload,
            deliveries: Vec::new(),
        });
    }
    let service = app
        .state::<TaskService>()
        .ok_or(EmitDurableError::Submit(TaskSubmitError::Closed))?;
    let durable = app
        .state::<TaskStoreScope>()
        .is_some_and(|scope| scope.locality() != TaskStoreLocality::Memory);
    if !durable {
        return Err(EmitDurableError::DurableStorageRequired);
    }
    let event_id = key.map_or_else(next_event_id, |key| keyed_event_id(E::NAME, key));
    let deliveries: Prepared = subscribers
        .iter()
        .map(|handler| {
            let task = DurableEventDelivery {
                event: E::NAME.to_owned(),
                handler: handler.handler.to_owned(),
                payload: payload.clone(),
            };
            (task, idempotency_key(&event_id, handler.handler))
        })
        .collect();
    let limit = input_limit(service.settings().ready_bytes);
    if deliveries.iter().any(|(task, _)| !task.fits(limit)) {
        return Err(EmitDurableError::Encode(Reject::TooLarge));
    }
    Ok(Publication {
        identity: E::NAME,
        payload,
        deliveries,
    })
}

/// 其余订阅者是 at-most-once：durable 记录已接纳时它们被拒收只计入 Event 指标，返回错误会让调用方重发、
/// 不带 key 的 durable 订阅者再执行一次；没有 durable 订阅者时结局与 `emit` 相同。
fn emit_plain(
    app: &AppCtx,
    identity: &'static str,
    payload: Bytes,
    durable: bool,
) -> Result<(), EmitDurableError> {
    let outcome = app
        .state::<EventService>()
        .ok_or(Reject::Closed)
        .and_then(|service| service.emit_beside_durable(identity, payload));
    match outcome {
        Err(reject) if durable => {
            tracing::debug!(
                event_name = identity,
                reject = reject.code(),
                "non-durable subscribers did not accept the event"
            );
            Ok(())
        }
        outcome => outcome.map_err(EmitDurableError::Emit),
    }
}

/// 各订阅者的记录分别提交，不在同一事务里：后面的失败不撤销前面的接纳。
pub(super) async fn submit_each<F, Fut>(
    deliveries: Prepared,
    mut submit: F,
) -> Result<(), EmitDurableError>
where
    F: FnMut(DurableEventDelivery, String) -> Fut,
    Fut: Future<Output = Result<(), TaskSubmitError>>,
{
    let mut admitted = Vec::new();
    for (task, key) in deliveries {
        let handler = task.handler.clone();
        if let Err(error) = submit(task, key).await {
            return Err(match submit_error(error) {
                EmitDurableError::Submit(error) if !admitted.is_empty() => {
                    EmitDurableError::PartiallyAdmitted { admitted, error }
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
) -> Result<(), EmitDurableError>
where
    F: FnMut(DurableEventDelivery, String) -> Fut,
    Fut: Future<Output = Result<R, TaskSubmitError>>,
{
    for (task, key) in deliveries {
        submit(task, key).await.map_err(submit_error)?;
    }
    Ok(())
}
