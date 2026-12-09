use super::error::EmitError;
#[cfg(feature = "task-sql")]
use super::publication::submit_together;
use super::publication::{emit_plain, publication, submit_batch, Publication};
use crate::event::Event;
#[cfg(feature = "task-sql")]
use crate::task::AppCtxTasks as _;
use crate::task::{IdempotencyKey, TaskSubmitError};
use kxed_core::AppCtx;
use std::future::Future;
use std::pin::Pin;
use std::task::{Context, Poll};

#[cfg(feature = "task-sql")]
use sea_orm::DatabaseTransaction as Transaction;

/// 没有 SQL Task 存储时事务无从获得：空枚举让 `.within` 不必存在，字段类型仍然统一。
#[cfg(not(feature = "task-sql"))]
enum Transaction {}

type Prepare<E> = fn(&AppCtx, &E, Option<&IdempotencyKey>, bool) -> Result<Publication, EmitError>;
type Running<'a> = Pin<Box<dyn Future<Output = Result<(), EmitError>> + Send + 'a>>;

/// 一次发布投递全部订阅者，发布写法与订阅者的种类无关：每个 `#[on(E, durable)]` 订阅者各接纳一条持久 Task，
/// 进程崩溃、重启或换进程执行都不丢；缺省与 `every_process` 订阅者不带 `.within` 时至多一次，带 `.within` 时在提交后至少一次。
/// 不带 `.within` 且没有 durable 订阅者时不要求 Task 存储。
pub trait AppCtxEvent {
    /// `ctx.emit(event).await?` 立即发布；`.key(..)` 与 `.within(..)` 见 [`Emit`]。
    fn emit<E: Event>(&self, event: E) -> Emit<'_, E>;
}

impl<C: AsRef<AppCtx> + ?Sized> AppCtxEvent for C {
    fn emit<E: Event>(&self, event: E) -> Emit<'_, E> {
        Emit::new(self.as_ref(), event)
    }
}

/// `ctx.emit(event)` 返回的发布 future，`.await` 才真正发布。不带 `.within` 时 durable 订阅者的记录整批一次接纳，全成或全不成，失败返回单条的 `Submit` 错误；只有存储不支持整批接纳而退回逐条并发接纳时才会 `PartiallyAdmitted`。
/// 带 `.within` 时回滚事务即撤销全部。它本身是 `Future`：`let _ = ctx.emit(e);` 触发 clippy 的 `let_underscore_future`，没有 `.await` 就丢弃时写一条 warn。
#[must_use = "an event is published only when the Emit future is awaited"]
pub struct Emit<'a, E> {
    app: &'a AppCtx,
    event: Unpublished<E>,
    key: Option<String>,
    transaction: Option<&'a Transaction>,
    prepare: Prepare<E>,
    running: Option<Running<'a>>,
}

/// 首次 poll 前持有事件；从未 poll 就被丢弃说明调用方漏了 `.await`，事件没有发布。
struct Unpublished<E> {
    name: &'static str,
    event: Option<E>,
}

impl<E> Drop for Unpublished<E> {
    fn drop(&mut self) {
        if self.event.is_some() {
            tracing::warn!(
                event_name = self.name,
                "ctx.emit(..) was dropped without .await; the event was not published"
            );
        }
    }
}

impl<'a, E: Event> Emit<'a, E> {
    pub fn new(app: &'a AppCtx, event: E) -> Self {
        Emit {
            app,
            event: Unpublished {
                name: E::NAME,
                event: Some(event),
            },
            key: None,
            transaction: None,
            prepare: publication::<E>,
            running: None,
        }
    }
}

impl<'a, E> Emit<'a, E> {
    /// 事件的稳定幂等键（如订单号）：Task 存储保留期内同一事件类型、同一 key、同一内容的重发对已接纳的投递记录直接去重；
    /// 不带 `.within` 时缺省与 `every_process` 订阅者每次 `.await` 都会执行。同一 key 换了内容返回 `Submit(IdempotencyConflict)`。
    /// 合法性总按 Task 幂等键的规则判定；`CommitUnknown` 与 `PartiallyAdmitted` 后照原样重发即可。
    pub fn key(mut self, key: impl Into<String>) -> Self {
        self.key = Some(key.into());
        self
    }

    /// 键可有可无时用：`None` 等于不设键，链式写法不必拆开。
    pub fn maybe_key(mut self, key: Option<impl Into<String>>) -> Self {
        self.key = key.map(Into::into);
        self
    }

    /// 在调用方的 sea-orm 事务里接纳本次发布，全部订阅者在事务提交后才执行，回滚则一个都不执行；
    /// 事务须开在 Task 存储所在的数据库上（SQLite 用 `BeginWrite::begin_write` 开），返回错误时调用方回滚（`?` 丢弃事务即回滚）。
    /// 只收事务是为了让这条错误分类成立。需要 `task-sqlite`、`task-postgres` 或 `task-mysql` feature。
    #[cfg(feature = "task-sql")]
    pub fn within<'c>(self, transaction: &'c sea_orm::DatabaseTransaction) -> Emit<'c, E>
    where
        'a: 'c,
    {
        Emit {
            app: self.app,
            event: self.event,
            key: self.key,
            transaction: Some(transaction),
            prepare: self.prepare,
            running: self.running,
        }
    }
}

/// 只把事件移出、从不把它钉住，所以 `Emit` 对任何 `E` 都可以是 `Unpin`。
impl<E> Unpin for Emit<'_, E> {}

/// 不约束 `E: Event`：约束只写在 `emit` 上，缺 `#[event]` 时报错落在发布处。
/// 首次 poll 时同步编码事件，内部 future 不持有事件。
impl<E> Future for Emit<'_, E> {
    type Output = Result<(), EmitError>;

    fn poll(self: Pin<&mut Self>, cx: &mut Context<'_>) -> Poll<Self::Output> {
        let this = self.get_mut();
        let mut running = match (this.running.take(), this.event.event.take()) {
            (Some(running), _) => running,
            (None, Some(event)) => start(
                this.app,
                this.key.take(),
                this.transaction,
                this.prepare,
                &event,
            ),
            (None, None) => unreachable!("Emit keeps its event until the first poll starts it"),
        };
        let outcome = running.as_mut().poll(cx);
        this.running = Some(running);
        outcome
    }
}

fn start<'a, E>(
    app: &'a AppCtx,
    key: Option<String>,
    transaction: Option<&'a Transaction>,
    prepare: Prepare<E>,
    event: &E,
) -> Running<'a> {
    #[cfg(feature = "task-sql")]
    let fresh_keys = key.is_none();
    let key = match key.map(IdempotencyKey::new).transpose() {
        Ok(key) => key,
        Err(error) => {
            let error = EmitError::Submit(TaskSubmitError::from(error));
            return Box::pin(std::future::ready(Err(error)));
        }
    };
    let prepared = prepare(app, event, key.as_ref(), transaction.is_some());
    match transaction {
        None => Box::pin(async move {
            let Publication {
                identity,
                payload,
                deliveries,
            } = prepared?;
            let durable = !deliveries.is_empty();
            if durable {
                submit_batch(app, deliveries).await?;
            }
            emit_plain(app, identity, payload, durable)
        }),
        #[cfg(feature = "task-sql")]
        Some(transaction) => Box::pin(crate::task::storage::within_one_transaction(
            fresh_keys,
            async move {
                submit_together(prepared?.deliveries, |task, key| {
                    app.submit(task).key(key).within(transaction)
                })
                .await
            },
        )),
        #[cfg(not(feature = "task-sql"))]
        Some(never) => match *never {},
    }
}
