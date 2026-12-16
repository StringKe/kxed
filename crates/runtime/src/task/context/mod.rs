use crate::task::contract::TaskFuture;
use crate::task::{ChildKey, IdempotencyKey, MapEmitError, TaskControlError, TaskId, TaskMode};
use std::collections::HashSet;
use std::fmt::{Debug, Formatter};
use std::sync::atomic::{AtomicBool, AtomicU32, Ordering};
use std::sync::Arc;
use std::time::SystemTime;
mod attempt;
mod cancellation;
pub(crate) mod deadline;
mod origin;
mod progress;
#[cfg(test)]
mod tests;

pub(crate) use attempt::AttemptControl;
pub(crate) use cancellation::Cancellation;
pub use cancellation::CancellationToken;
pub use origin::TaskOrigin;
pub(crate) use progress::{Forwarding, ProgressReply, ProgressRequest};

/// 后台任务执行上下文：经 `AppCtxAccess` 暴露当前执行进程的服务状态与配置，并携带任务标识、重试序号、幂等键、取消令牌与审计操作者。
#[derive(Clone)]
pub struct TaskCtx {
    pub(crate) id: TaskId,
    pub(crate) attempt: u32,
    pub(crate) mode: TaskMode,
    pub(crate) origin: TaskOrigin,
    pub(crate) deadline: Option<SystemTime>,
    pub(crate) cancellation: Arc<Cancellation>,
    /// 进程停机或任务预排空协作信号，与业务 `TaskHandle::cancel()` 严格解耦。
    pub(crate) drain: CancellationToken,
    pub(crate) idempotency_key: Option<IdempotencyKey>,
    pub(crate) app: kxed_core::AppCtx,
    pub(crate) actor: kxed_core::audit::Actor,
    /// 只有 Normal Task attempt 才有，转发执行时进度经控制面送回持有 attempt 的进程；其余上下文的检查点与推迟返回 `Unsupported`。
    pub(crate) attempt_control: Option<Arc<AttemptControl>>,
    /// 标记本次执行是否抑制 Cron 自动心跳输出（适用于部分失败仍返回 `Ok` 的批处理任务）。
    pub(crate) heartbeat_suppressed: Arc<AtomicBool>,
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

    /// 本实例是否已进入停机排空或任务预排空阶段；业务主动 `TaskHandle::cancel()` 不会置位此信号。
    pub fn is_draining(&self) -> bool {
        self.drain.is_cancelled()
    }

    /// 返回本实例停机/预排空协作令牌，供长任务在 `select!` 中感知排空并调用 [`TaskCtx::yield_for_handoff`]。
    pub fn drain_token(&self) -> CancellationToken {
        self.drain.clone()
    }

    /// 抑制本次执行结算后的 Cron 自动心跳日志：适用于部分子项失败但任务以 `Ok` 收尾的场景。
    pub fn suppress_heartbeat(&self) {
        self.heartbeat_suppressed.store(true, Ordering::Release);
    }

    /// 查询本次执行是否已标记抑制 Cron 自动心跳日志。
    pub fn is_heartbeat_suppressed(&self) -> bool {
        self.heartbeat_suppressed.load(Ordering::Acquire)
    }
}

#[cfg(test)]
impl TaskCtx {
    pub(crate) fn probe() -> Self {
        Self {
            id: TaskId::from_bytes([7; 16]),
            attempt: 1,
            mode: TaskMode::Normal,
            origin: TaskOrigin::Instance(crate::task::InstanceTrigger::Now),
            deadline: None,
            cancellation: Arc::new(Cancellation::new(None)),
            drain: CancellationToken::new(),
            idempotency_key: None,
            app: kxed_core::AppCtx::new(Default::default()),
            actor: kxed_core::audit::Actor::system(),
            attempt_control: None,
            heartbeat_suppressed: Arc::new(AtomicBool::new(false)),
        }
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
            .field("draining", &self.is_draining())
            .finish()
    }
}

/// Map 与 MapReduce 任务在扇出阶段的执行上下文，用于发射子任务并封存子图。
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

    /// 名字带 child：`MapCtx` 经 `AsRef<AppCtx>` 也有 `AppCtxEvent::emit`，同名固有方法会把事件发布遮蔽掉。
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

/// MapReduce 任务在归约阶段的执行上下文，按子任务键顺序流式产出全部子任务终态。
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
