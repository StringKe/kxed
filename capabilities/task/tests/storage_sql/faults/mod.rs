use super::service_support::{options, until, Host, Probe};
use super::support::DatabaseFixture;
use bytes::Bytes;
use counters::{take, ClaimInFlight};
use kxed_core::audit::Actor;
use kxed_task::storage::{
    ClaimedTasks, CronAdmission, CronAdvance, SqlTaskStore, StoredTask, TaskAdmission,
    TaskCheckpoint, TaskClaim, TaskLease, TaskSnapshot, TaskStore, TaskStoreError,
};
use kxed_task::{InstanceTrigger, TaskFuture, TaskId, TaskOutcome, TaskStatus};
use std::sync::atomic::{AtomicBool, AtomicI64, AtomicU64, AtomicUsize, Ordering};
use std::sync::Arc;
use std::time::Duration;

mod checkpoint;
mod claim_admission;
mod confirmation;
mod counters;
mod cron;
mod cron_claim;
mod cron_store;
mod dispatcher;
mod dispatcher_exit;
mod drain;
mod graph;
mod interrupted_claim;
mod isolation;
mod linked;
mod remote_observe;
mod renewal;
mod results;
mod scheduling;
mod shutdown;

pub(crate) struct FaultStore {
    inner: SqlTaskStore,
    lose_admission_reply: AtomicBool,
    hold_admission_reply: AtomicBool,
    drop_admission: AtomicBool,
    admitted: std::sync::Mutex<Option<TaskId>>,
    block_cancel: AtomicBool,
    corrupt_cancel: AtomicBool,
    lose_cancel_reply: AtomicBool,
    cancel_calls: AtomicUsize,
    block_finish: AtomicBool,
    pub(crate) finish_calls: AtomicUsize,
    lose_cron_registration_reply: AtomicBool,
    lose_cron_replace_reply: AtomicBool,
    fail_cron_clock: AtomicBool,
    lag_cron_clock_millis: AtomicI64,
    fail_clock_after_cron_replace: AtomicBool,
    replace_before_cron_replace: std::sync::Mutex<Option<CronAdmission>>,
    advance_before_cron_replace: std::sync::Mutex<Option<CronAdvance>>,
    lose_cron_advance_reply: AtomicBool,
    lose_child_reply: AtomicBool,
    hold_child_reply_millis: AtomicU64,
    lose_map_checkpoint_reply: AtomicBool,
    pub(crate) corrupt_finish: AtomicBool,
    corrupt_claim: AtomicBool,
    panic_claim: AtomicBool,
    claim_limit: AtomicUsize,
    delay_claim_reply_millis: AtomicU64,
    slow_claim_millis: AtomicU64,
    slow_release_millis: AtomicU64,
    releases_in_flight: AtomicUsize,
    max_releases_in_flight: AtomicUsize,
    fail_renewals: AtomicUsize,
    fail_observations: AtomicUsize,
    corrupt_observations: AtomicBool,
    observations: AtomicUsize,
    fail_claims: AtomicUsize,
    interrupt_claims: AtomicBool,
    fail_cron_scans: AtomicUsize,
    corrupt_cron_scan: AtomicBool,
    claim_overshoot: AtomicUsize,
    claims_in_flight: AtomicUsize,
    max_claims_in_flight: AtomicUsize,
    inspections: std::sync::Mutex<std::collections::HashMap<TaskId, usize>>,
    graph_reads: std::sync::Mutex<Vec<(Option<u32>, usize)>>,
    graph_appends: std::sync::Mutex<Vec<usize>>,
    graph_pending_reads: AtomicUsize,
    fail_checkpoints: AtomicUsize,
    lose_first_begin_replies: AtomicBool,
    hold_reply: std::sync::Mutex<Option<TaskStatus>>,
    first_begin_lease: std::sync::Mutex<Option<TaskLease>>,
    fail_finishes: AtomicUsize,
    lose_finish_replies: AtomicUsize,
    claimed: AtomicUsize,
    fail_prunes: AtomicUsize,
    fail_first_cron_schedule: AtomicBool,
    failing_cron: std::sync::Mutex<Option<kxed_task::CronScheduleId>>,
}

impl FaultStore {
    pub(crate) fn new(inner: SqlTaskStore) -> Arc<Self> {
        Arc::new(Self {
            inner,
            lose_admission_reply: AtomicBool::new(false),
            hold_admission_reply: AtomicBool::new(false),
            drop_admission: AtomicBool::new(false),
            admitted: std::sync::Mutex::new(None),
            block_cancel: AtomicBool::new(false),
            corrupt_cancel: AtomicBool::new(false),
            lose_cancel_reply: AtomicBool::new(false),
            cancel_calls: AtomicUsize::new(0),
            block_finish: AtomicBool::new(false),
            finish_calls: AtomicUsize::new(0),
            lose_cron_registration_reply: AtomicBool::new(false),
            lose_cron_replace_reply: AtomicBool::new(false),
            fail_cron_clock: AtomicBool::new(false),
            lag_cron_clock_millis: AtomicI64::new(0),
            fail_clock_after_cron_replace: AtomicBool::new(false),
            replace_before_cron_replace: std::sync::Mutex::new(None),
            advance_before_cron_replace: std::sync::Mutex::new(None),
            lose_cron_advance_reply: AtomicBool::new(false),
            lose_child_reply: AtomicBool::new(false),
            hold_child_reply_millis: AtomicU64::new(0),
            lose_map_checkpoint_reply: AtomicBool::new(false),
            corrupt_finish: AtomicBool::new(false),
            corrupt_claim: AtomicBool::new(false),
            panic_claim: AtomicBool::new(false),
            claim_limit: AtomicUsize::new(usize::MAX),
            delay_claim_reply_millis: AtomicU64::new(0),
            slow_claim_millis: AtomicU64::new(0),
            slow_release_millis: AtomicU64::new(0),
            releases_in_flight: AtomicUsize::new(0),
            max_releases_in_flight: AtomicUsize::new(0),
            fail_renewals: AtomicUsize::new(0),
            fail_observations: AtomicUsize::new(0),
            corrupt_observations: AtomicBool::new(false),
            observations: AtomicUsize::new(0),
            fail_claims: AtomicUsize::new(0),
            interrupt_claims: AtomicBool::new(false),
            fail_cron_scans: AtomicUsize::new(0),
            corrupt_cron_scan: AtomicBool::new(false),
            claim_overshoot: AtomicUsize::new(0),
            claims_in_flight: AtomicUsize::new(0),
            max_claims_in_flight: AtomicUsize::new(0),
            inspections: std::sync::Mutex::new(std::collections::HashMap::new()),
            graph_reads: std::sync::Mutex::new(Vec::new()),
            graph_appends: std::sync::Mutex::new(Vec::new()),
            graph_pending_reads: AtomicUsize::new(0),
            fail_checkpoints: AtomicUsize::new(0),
            lose_first_begin_replies: AtomicBool::new(false),
            hold_reply: std::sync::Mutex::new(None),
            first_begin_lease: std::sync::Mutex::new(None),
            fail_finishes: AtomicUsize::new(0),
            lose_finish_replies: AtomicUsize::new(0),
            claimed: AtomicUsize::new(0),
            fail_prunes: AtomicUsize::new(0),
            fail_first_cron_schedule: AtomicBool::new(false),
            failing_cron: std::sync::Mutex::new(None),
        })
    }
}

impl TaskStore for FaultStore {
    fn admit(&self, task: TaskAdmission) -> TaskFuture<'_, Result<TaskId, TaskStoreError>> {
        Box::pin(async move {
            if self.drop_admission.swap(false, Ordering::AcqRel) {
                return Err(TaskStoreError::CommitUnknown(task.id));
            }
            let id = self.inner.admit(task).await?;
            *self.admitted.lock().unwrap() = Some(id);
            if self.hold_admission_reply.load(Ordering::Acquire) {
                std::future::pending::<()>().await;
            }
            if self.lose_admission_reply.swap(false, Ordering::AcqRel) {
                return Err(TaskStoreError::CommitUnknown(id));
            }
            Ok(id)
        })
    }

    fn get(&self, id: TaskId) -> TaskFuture<'_, Result<Option<StoredTask>, TaskStoreError>> {
        self.inner.get(id)
    }
    fn inspect(&self, id: TaskId) -> TaskFuture<'_, Result<Option<TaskSnapshot>, TaskStoreError>> {
        *self.inspections.lock().unwrap().entry(id).or_default() += 1;
        self.inner.inspect(id)
    }
    fn observe_lease(
        &self,
        lease: TaskLease,
    ) -> TaskFuture<'_, Result<Option<kxed_task::storage::TaskLeaseSnapshot>, TaskStoreError>> {
        self.observations.fetch_add(1, Ordering::AcqRel);
        if take(&self.fail_observations) {
            return Box::pin(async { Err(TaskStoreError::Unavailable) });
        }
        if self.corrupt_observations.load(Ordering::Acquire) {
            return Box::pin(async { Err(TaskStoreError::CorruptRecord) });
        }
        self.inner.observe_lease(lease)
    }
    fn claim(
        &self,
        mut request: TaskClaim,
    ) -> TaskFuture<'_, Result<Vec<StoredTask>, TaskStoreError>> {
        request.limit = request.limit.min(self.claim_limit.load(Ordering::Acquire))
            + self.claim_overshoot.load(Ordering::Acquire);
        Box::pin(async move {
            if self.corrupt_claim.load(Ordering::Acquire) {
                return Err(TaskStoreError::CorruptRecord);
            }
            assert!(
                !self.panic_claim.load(Ordering::Acquire),
                "injected claim panic"
            );
            if take(&self.fail_claims) {
                return Err(TaskStoreError::Unavailable);
            }
            let in_flight = self.claims_in_flight.fetch_add(1, Ordering::AcqRel) + 1;
            self.max_claims_in_flight
                .fetch_max(in_flight, Ordering::AcqRel);
            let counted = ClaimInFlight(&self.claims_in_flight);
            let slow = self.slow_claim_millis.load(Ordering::Acquire);
            tokio::time::sleep(Duration::from_millis(slow)).await;
            let records = self.inner.claim(request).await;
            drop(counted);
            let records = records?;
            self.claimed.fetch_add(records.len(), Ordering::AcqRel);
            if !records.is_empty() {
                let delay = self.delay_claim_reply_millis.swap(0, Ordering::AcqRel);
                tokio::time::sleep(Duration::from_millis(delay)).await;
            }
            Ok(records)
        })
    }
    fn claim_rounds(
        &self,
        request: TaskClaim,
    ) -> TaskFuture<'_, Result<ClaimedTasks, TaskStoreError>> {
        Box::pin(async move {
            let tasks = self.claim(request).await?;
            // 领到部分租约后的续领失败：已领到的照常返回，并带出打断它的错误。
            let interrupted =
                !tasks.is_empty() && self.interrupt_claims.swap(false, Ordering::AcqRel);
            let interrupted = interrupted.then_some(TaskStoreError::Unavailable);
            Ok(ClaimedTasks { tasks, interrupted })
        })
    }
    fn renew(
        &self,
        lease: TaskLease,
        duration: Duration,
    ) -> TaskFuture<'_, Result<bool, TaskStoreError>> {
        if take(&self.fail_renewals) {
            return Box::pin(async { Err(TaskStoreError::Unavailable) });
        }
        self.inner.renew(lease, duration)
    }
    fn checkpoint(
        &self,
        lease: TaskLease,
        checkpoint: TaskCheckpoint,
    ) -> TaskFuture<'_, Result<bool, TaskStoreError>> {
        if take(&self.fail_checkpoints) {
            return Box::pin(async { Err(TaskStoreError::Unavailable) });
        }
        // 第一个租约的 begin 照常提交，但每次确认都丢失，直到本机放弃；其余检查点与后续租约不受影响。
        if self.lose_first_begin_replies.load(Ordering::Acquire)
            && checkpoint.status == TaskStatus::Running
            && *self.first_begin_lease.lock().unwrap().get_or_insert(lease) == lease
        {
            return Box::pin(async move {
                self.inner.checkpoint(lease, checkpoint).await?;
                Err(TaskStoreError::CommitUnknown(lease.id))
            });
        }
        // 指定状态的检查点已提交而答复一直不回：停机只能丢弃仍在等待的写入。
        if *self.hold_reply.lock().unwrap() == Some(checkpoint.status) {
            return Box::pin(async move {
                self.inner.checkpoint(lease, checkpoint).await?;
                *self.first_begin_lease.lock().unwrap() = Some(lease);
                std::future::pending().await
            });
        }
        self.inner.checkpoint(lease, checkpoint)
    }

    fn finish(
        &self,
        lease: TaskLease,
        status: TaskStatus,
        result: Bytes,
        retention: Duration,
    ) -> TaskFuture<'_, Result<bool, TaskStoreError>> {
        Box::pin(async move {
            self.finish_calls.fetch_add(1, Ordering::AcqRel);
            if self.corrupt_finish.load(Ordering::Acquire) {
                return Err(TaskStoreError::CorruptRecord);
            }
            if self.block_finish.load(Ordering::Acquire) {
                std::future::pending::<()>().await;
            }
            if take(&self.fail_finishes) {
                return Err(TaskStoreError::Unavailable);
            }
            let won = self.inner.finish(lease, status, result, retention).await?;
            if take(&self.lose_finish_replies) {
                return Err(TaskStoreError::CommitUnknown(lease.id));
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
        Box::pin(async move {
            self.cancel_calls.fetch_add(1, Ordering::AcqRel);
            if self.block_cancel.load(Ordering::Acquire) {
                return Err(TaskStoreError::Unavailable);
            }
            if self.corrupt_cancel.load(Ordering::Acquire) {
                return Err(TaskStoreError::CorruptRecord);
            }
            let status = self.inner.cancel(id, result, retention, actor).await?;
            if self.lose_cancel_reply.swap(false, Ordering::AcqRel) {
                return Err(TaskStoreError::CommitUnknown(id));
            }
            Ok(status)
        })
    }
    fn release(&self, lease: TaskLease) -> TaskFuture<'_, Result<bool, TaskStoreError>> {
        Box::pin(async move {
            let in_flight = self.releases_in_flight.fetch_add(1, Ordering::AcqRel) + 1;
            self.max_releases_in_flight
                .fetch_max(in_flight, Ordering::AcqRel);
            let counted = ClaimInFlight(&self.releases_in_flight);
            let slow = self.slow_release_millis.load(Ordering::Acquire);
            tokio::time::sleep(Duration::from_millis(slow)).await;
            drop(counted);
            self.inner.release(lease).await
        })
    }
    fn prune(&self, limit: usize) -> TaskFuture<'_, Result<u64, TaskStoreError>> {
        if take(&self.fail_prunes) {
            return Box::pin(async { Err(TaskStoreError::Unavailable) });
        }
        self.inner.prune(limit)
    }
    fn health(&self) -> TaskFuture<'_, Result<(), TaskStoreError>> {
        self.inner.health()
    }
}
