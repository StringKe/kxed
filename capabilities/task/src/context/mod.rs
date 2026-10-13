use crate::contract::TaskFuture;
use crate::{
    ChildKey, CronOccurrenceId, IdempotencyKey, InstanceTrigger, MapEmitError, TaskControlError,
    TaskId, TaskMode,
};
use std::collections::HashSet;
use std::fmt::{Debug, Formatter};
use std::sync::atomic::{AtomicBool, AtomicU32, Ordering};
use std::sync::Arc;
use std::time::SystemTime;
use tokio::sync::Notify;
pub(crate) mod deadline;
#[cfg(test)]
mod tests;

#[derive(Default)]
struct CancellationSignal {
    cancelled: AtomicBool,
    notify: Notify,
}

impl CancellationSignal {
    fn cancel(&self) {
        if !self.cancelled.swap(true, Ordering::AcqRel) {
            self.notify.notify_waiters();
        }
    }

    fn is_cancelled(&self) -> bool {
        self.cancelled.load(Ordering::Acquire)
    }

    async fn cancelled(&self) {
        loop {
            let notified = self.notify.notified();
            if self.is_cancelled() {
                return;
            }
            notified.await;
        }
    }
}

#[derive(Clone, Default)]
pub struct CancellationToken {
    signal: Arc<CancellationSignal>,
}

impl CancellationToken {
    pub fn new() -> Self {
        Self::default()
    }

    pub fn cancel(&self) {
        self.signal.cancel();
    }

    pub fn is_cancelled(&self) -> bool {
        self.signal.is_cancelled()
    }

    pub async fn cancelled(&self) {
        self.signal.cancelled().await;
    }
}

impl Debug for CancellationToken {
    fn fmt(&self, formatter: &mut Formatter<'_>) -> std::fmt::Result {
        formatter
            .debug_struct("CancellationToken")
            .field("cancelled", &self.is_cancelled())
            .finish()
    }
}

impl PartialEq for CancellationToken {
    fn eq(&self, other: &Self) -> bool {
        Arc::ptr_eq(&self.signal, &other.signal)
    }
}

impl Eq for CancellationToken {}

pub(crate) struct Cancellation {
    local: CancellationToken,
    linked: Option<CancellationToken>,
}

impl Cancellation {
    pub fn new(linked: Option<CancellationToken>) -> Self {
        Self {
            local: CancellationToken::new(),
            linked,
        }
    }

    pub fn cancel(&self) {
        self.local.cancel();
    }

    pub fn is_cancelled(&self) -> bool {
        self.local.is_cancelled()
            || self
                .linked
                .as_ref()
                .is_some_and(CancellationToken::is_cancelled)
    }

    pub async fn cancelled(&self) {
        if let Some(linked) = &self.linked {
            tokio::select! {
                _ = self.local.cancelled() => {},
                _ = linked.cancelled() => {},
            }
        } else {
            self.local.cancelled().await;
        }
    }

    pub fn linked(&self) -> Option<CancellationToken> {
        self.linked.clone()
    }
}

impl Default for Cancellation {
    fn default() -> Self {
        Self::new(None)
    }
}

/// state、config 与 `app()` 取自实际执行进程（经 `AppCtxAccess`），不携带提交方的 request scope 或 HTTP identity。
#[derive(Clone)]
pub struct TaskCtx {
    pub(crate) id: TaskId,
    pub(crate) attempt: u32,
    pub(crate) mode: TaskMode,
    pub(crate) origin: TaskOrigin,
    pub(crate) deadline: Option<SystemTime>,
    pub(crate) cancellation: Arc<Cancellation>,
    pub(crate) idempotency_key: Option<IdempotencyKey>,
    pub(crate) app: kxed_core::AppCtx,
    pub(crate) actor: kxed_core::audit::Actor,
}

impl TaskCtx {
    /// 审计操作者随任务传递：提交者、Cron occurrence 为 `cron`，没有作用域的提交为 `system`。
    pub fn actor(&self) -> &kxed_core::audit::Actor {
        &self.actor
    }

    pub const fn id(&self) -> TaskId {
        self.id
    }

    pub const fn attempt(&self) -> u32 {
        self.attempt
    }

    pub const fn mode(&self) -> TaskMode {
        self.mode
    }

    pub fn origin(&self) -> &TaskOrigin {
        &self.origin
    }

    pub const fn deadline(&self) -> Option<SystemTime> {
        self.deadline
    }

    pub fn idempotency_key(&self) -> Option<&IdempotencyKey> {
        self.idempotency_key.as_ref()
    }

    /// 同一条记录的每次 attempt 都相同：提交带了键就是它，否则由 TaskId 派生。外部副作用按它去重。
    pub fn delivery_key(&self) -> IdempotencyKey {
        match &self.idempotency_key {
            Some(key) => key.clone(),
            None => IdempotencyKey::new(format!("task-{}", self.id)).expect(
                "a TaskId-derived key is non-empty and shorter than the idempotency key limit",
            ),
        }
    }

    pub fn is_cancelled(&self) -> bool {
        self.cancellation.is_cancelled()
    }

    pub async fn cancelled(&self) {
        self.cancellation.cancelled().await;
    }
}

impl AsRef<kxed_core::AppCtx> for TaskCtx {
    fn as_ref(&self) -> &kxed_core::AppCtx {
        &self.app
    }
}

impl<C> AsRef<kxed_core::AppCtx> for MapCtx<C> {
    fn as_ref(&self) -> &kxed_core::AppCtx {
        &self.task.app
    }
}

impl<T> AsRef<kxed_core::AppCtx> for ReduceCtx<T> {
    fn as_ref(&self) -> &kxed_core::AppCtx {
        &self.task.app
    }
}

impl Debug for TaskCtx {
    fn fmt(&self, formatter: &mut Formatter<'_>) -> std::fmt::Result {
        formatter
            .debug_struct("TaskCtx")
            .field("id", &self.id)
            .field("attempt", &self.attempt)
            .field("mode", &self.mode)
            .field("origin", &self.origin)
            .field("deadline", &self.deadline)
            .field("idempotency_key", &self.idempotency_key)
            .field("actor", &self.actor)
            .field("cancelled", &self.is_cancelled())
            .finish()
    }
}

#[derive(Clone, Debug, PartialEq, Eq, serde::Serialize, serde::Deserialize)]
pub enum TaskOrigin {
    Instance(InstanceTrigger),
    Cron(CronOccurrenceId),
}

pub struct MapCtx<C> {
    task: TaskCtx,
    emitter: Arc<dyn ChildEmitter<C>>,
}

impl<C: 'static> MapCtx<C> {
    pub(crate) fn new(task: TaskCtx, emitter: Arc<dyn ChildEmitter<C>>) -> Self {
        Self { task, emitter }
    }

    pub fn task(&self) -> &TaskCtx {
        &self.task
    }

    /// 名字带 child：`MapCtx` 经 `AsRef<AppCtx>` 也有 `AppCtxEvents::emit`，同名固有方法会把事件发布遮蔽掉。
    pub async fn emit_child(&self, key: ChildKey, child: C) -> Result<(), MapEmitError> {
        self.emitter.emit_child(key, child).await
    }

    /// 按顺序接纳一批 child，语义等同逐个 `emit_child`；重复 key、总数超限或编码失败会在写入任何 child 前整批拒绝。
    /// 持久模式按 `GRAPH_APPEND_BATCH` 分块原子提交，一次存储往返接纳一块；后续块失败时已提交的块保留，map 重放得到相同记录。
    pub async fn emit_children<I>(&self, children: I) -> Result<(), MapEmitError>
    where
        I: IntoIterator<Item = (ChildKey, C)>,
    {
        let children = children.into_iter().collect();
        self.emitter.emit_children(children).await
    }

    pub async fn seal(&self) -> Result<(), MapEmitError> {
        self.emitter.seal().await
    }
}

impl<C> Clone for MapCtx<C> {
    fn clone(&self) -> Self {
        Self {
            task: self.task.clone(),
            emitter: self.emitter.clone(),
        }
    }
}

impl<C: 'static> Debug for MapCtx<C> {
    fn fmt(&self, formatter: &mut Formatter<'_>) -> std::fmt::Result {
        formatter
            .debug_struct("MapCtx")
            .field("task", &self.task)
            .finish_non_exhaustive()
    }
}

pub struct ReduceCtx<T> {
    task: TaskCtx,
    source: Arc<dyn ReduceSource<T>>,
    completed: Arc<AtomicU32>,
}

impl<T: 'static> ReduceCtx<T> {
    pub(crate) fn new(task: TaskCtx, source: Arc<dyn ReduceSource<T>>) -> Self {
        Self {
            task,
            source,
            completed: Arc::new(AtomicU32::new(0)),
        }
    }

    pub fn task(&self) -> &TaskCtx {
        &self.task
    }

    pub fn completed(&self) -> u32 {
        self.completed.load(Ordering::Acquire)
    }

    pub async fn next(&self) -> Result<Option<T>, TaskControlError> {
        let value = self.source.next().await?;
        if value.is_some() {
            self.completed.fetch_add(1, Ordering::AcqRel);
        }
        Ok(value)
    }
}

impl<T: 'static> Debug for ReduceCtx<T> {
    fn fmt(&self, formatter: &mut Formatter<'_>) -> std::fmt::Result {
        formatter
            .debug_struct("ReduceCtx")
            .field("task", &self.task)
            .field("completed", &self.completed())
            .finish_non_exhaustive()
    }
}

pub(crate) trait ChildEmitter<C>: Send + Sync + 'static {
    fn emit_child(&self, key: ChildKey, child: C) -> TaskFuture<'_, Result<(), MapEmitError>>;
    fn emit_children<'a>(
        &'a self,
        children: Vec<(ChildKey, C)>,
    ) -> TaskFuture<'a, Result<(), MapEmitError>>;
    fn seal(&self) -> TaskFuture<'_, Result<(), MapEmitError>>;
}

pub(crate) fn duplicate_key<'a>(
    emitted: &HashSet<ChildKey>,
    keys: impl IntoIterator<Item = &'a ChildKey>,
) -> Option<ChildKey> {
    let mut seen = HashSet::new();
    keys.into_iter()
        .find(|key| emitted.contains(*key) || !seen.insert(*key))
        .cloned()
}

pub(crate) trait ReduceSource<T>: Send + Sync + 'static {
    fn next(&self) -> TaskFuture<'_, Result<Option<T>, TaskControlError>>;
}
