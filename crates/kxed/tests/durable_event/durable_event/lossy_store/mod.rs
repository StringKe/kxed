//! 转发到 `SqlTaskStore` 的包装：`new` 只让第一次结算丢失、它的租约随之失效，模拟派发之后、确认之前进程崩溃；
//! `contending` 把第一次领到记录的领取改成持锁跳过：交还租约、空手返回并报告 `contended`。

use bytes::Bytes;
use kxed_core::audit::Actor;
use kxed_runtime::task::storage::{
    ClaimedTasks, Inspection, NameCount, SqlTaskStore, StatusCount, StoredTask, TaskAdmission,
    TaskCheckpoint, TaskClaim, TaskLease, TaskLeaseSnapshot, TaskStore, TaskStoreError,
};
use kxed_runtime::task::{TaskFuture, TaskId, TaskStatus};
use std::sync::atomic::{AtomicBool, AtomicU8, AtomicUsize, Ordering};
use std::sync::Mutex;
use std::time::Duration;

mod batch;
mod contended;
mod delegate;

pub(super) struct LossyStore {
    inner: SqlTaskStore,
    lose_next_finish: AtomicBool,
    lost: Mutex<Option<TaskLease>>,
    pub(super) settled: AtomicUsize,
    contend_next_claim: AtomicBool,
    pub(super) claimed_after_contention: AtomicUsize,
    batch: AtomicU8,
}

/// 整批接纳的三种答复：缺省不支持（发布退回逐条接纳），转发给真实存储，或整批拒绝。
pub(super) const UNSUPPORTED: u8 = 0;
pub(super) const FORWARD: u8 = 1;
pub(super) const REFUSE: u8 = 2;

impl LossyStore {
    pub(super) fn new(inner: SqlTaskStore) -> Self {
        Self {
            inner,
            lose_next_finish: AtomicBool::new(true),
            lost: Mutex::new(None),
            settled: AtomicUsize::new(0),
            contend_next_claim: AtomicBool::new(false),
            claimed_after_contention: AtomicUsize::new(0),
            batch: AtomicU8::new(UNSUPPORTED),
        }
    }

    pub(super) fn answer_batches(&self, answer: u8) {
        self.batch.store(answer, Ordering::Release);
    }

    pub(super) fn contending(inner: SqlTaskStore) -> Self {
        let store = Self::new(inner);
        store.lose_next_finish.store(false, Ordering::Release);
        store.contend_next_claim.store(true, Ordering::Release);
        store
    }

    fn is_lost(&self, lease: TaskLease) -> bool {
        *self.lost.lock().expect("lost lease") == Some(lease)
    }
}

impl TaskStore for LossyStore {
    fn sql_store(&self) -> Option<SqlTaskStore> {
        Some(self.inner.clone())
    }
    fn admit(&self, task: TaskAdmission) -> TaskFuture<'_, Result<TaskId, TaskStoreError>> {
        self.inner.admit(task)
    }
    fn admit_by(
        &self,
        task: TaskAdmission,
        deadline: tokio::time::Instant,
    ) -> TaskFuture<'_, Result<TaskId, TaskStoreError>> {
        self.inner.admit_by(task, deadline)
    }
    fn admit_all(
        &self,
        tasks: Vec<TaskAdmission>,
        deadline: tokio::time::Instant,
    ) -> TaskFuture<'_, Result<Vec<TaskId>, TaskStoreError>> {
        match self.batch.load(Ordering::Acquire) {
            FORWARD => self.inner.admit_all(tasks, deadline),
            REFUSE => Box::pin(async { Err(TaskStoreError::Overloaded) }),
            _ => Box::pin(async { Err(TaskStoreError::UnsupportedBackend) }),
        }
    }
    fn get(&self, id: TaskId) -> TaskFuture<'_, Result<Option<StoredTask>, TaskStoreError>> {
        self.inner.get(id)
    }
    fn inspect(&self, id: TaskId) -> TaskFuture<'_, Result<Inspection, TaskStoreError>> {
        self.inner.inspect(id)
    }
    fn settled_among(
        &self,
        ids: Vec<TaskId>,
    ) -> TaskFuture<'_, Result<Vec<TaskId>, TaskStoreError>> {
        self.inner.settled_among(ids)
    }
    fn observe_lease(
        &self,
        lease: TaskLease,
    ) -> TaskFuture<'_, Result<Option<TaskLeaseSnapshot>, TaskStoreError>> {
        self.inner.observe_lease(lease)
    }
    fn claim(&self, request: TaskClaim) -> TaskFuture<'_, Result<Vec<StoredTask>, TaskStoreError>> {
        self.inner.claim(request)
    }
    fn claim_rounds(
        &self,
        request: TaskClaim,
    ) -> TaskFuture<'_, Result<ClaimedTasks, TaskStoreError>> {
        Box::pin(async move {
            let mut claimed = self.inner.claim_rounds(request).await?;
            if claimed.tasks.is_empty() {
                return Ok(claimed);
            }
            if self.contend_next_claim.swap(false, Ordering::AcqRel) {
                for task in std::mem::take(&mut claimed.tasks) {
                    let lease = task.lease.expect("a claimed record carries its lease");
                    self.inner.release(lease).await?;
                }
                claimed.contended = true;
            } else {
                self.claimed_after_contention
                    .fetch_add(claimed.tasks.len(), Ordering::AcqRel);
            }
            Ok(claimed)
        })
    }
    /// 丢失结算的那个租约续不上，执行方随之放弃它，记录交还后被重新领取。
    fn renew(
        &self,
        lease: TaskLease,
        duration: Duration,
    ) -> TaskFuture<'_, Result<bool, TaskStoreError>> {
        if self.is_lost(lease) {
            return Box::pin(async { Ok(false) });
        }
        self.inner.renew(lease, duration)
    }
    fn checkpoint(
        &self,
        lease: TaskLease,
        checkpoint: TaskCheckpoint,
    ) -> TaskFuture<'_, Result<bool, TaskStoreError>> {
        self.inner.checkpoint(lease, checkpoint)
    }
    fn finish(
        &self,
        lease: TaskLease,
        status: TaskStatus,
        result: Bytes,
        retention: Duration,
    ) -> TaskFuture<'_, Result<bool, TaskStoreError>> {
        if self.lose_next_finish.swap(false, Ordering::AcqRel) {
            *self.lost.lock().expect("lost lease") = Some(lease);
        }
        if self.is_lost(lease) {
            return Box::pin(async { Err(TaskStoreError::Unavailable) });
        }
        Box::pin(async move {
            let won = self.inner.finish(lease, status, result, retention).await?;
            if won {
                self.settled.fetch_add(1, Ordering::AcqRel);
            }
            Ok(won)
        })
    }
    fn cancel(
        &self,
        id: TaskId,
        result: Bytes,
        retention: Duration,
        actor: Actor,
    ) -> TaskFuture<'_, Result<Option<TaskStatus>, TaskStoreError>> {
        self.inner.cancel(id, result, retention, actor)
    }
    fn cancel_by(
        &self,
        id: TaskId,
        result: Bytes,
        retention: Duration,
        actor: Actor,
        deadline: tokio::time::Instant,
    ) -> TaskFuture<'_, Result<Option<TaskStatus>, TaskStoreError>> {
        self.inner.cancel_by(id, result, retention, actor, deadline)
    }
    fn release(&self, lease: TaskLease) -> TaskFuture<'_, Result<bool, TaskStoreError>> {
        self.inner.release(lease)
    }
    fn prune(&self, limit: usize, grace: Duration) -> TaskFuture<'_, Result<u64, TaskStoreError>> {
        self.inner.prune(limit, grace)
    }
    fn health(&self) -> TaskFuture<'_, Result<(), TaskStoreError>> {
        self.inner.health()
    }
    fn hold_unexplained(
        &self,
        lease: TaskLease,
    ) -> TaskFuture<'_, Result<Option<u32>, TaskStoreError>> {
        self.inner.hold_unexplained(lease)
    }
    fn clock(&self) -> TaskFuture<'_, Result<i64, TaskStoreError>> {
        self.inner.clock()
    }
    fn name_census(&self) -> TaskFuture<'_, Result<Vec<NameCount>, TaskStoreError>> {
        self.inner.name_census()
    }
    fn status_census(&self) -> TaskFuture<'_, Result<Vec<StatusCount>, TaskStoreError>> {
        self.inner.status_census()
    }
}
