use super::service_support::{options, until, Host, Probe};
use super::support::DatabaseFixture;
use bytes::Bytes;
use kxed_core::audit::Actor;
use kxed_task::storage::{
    CronAdmission, CronAdvance, CronDue, CronOccurrenceQuery, CronScan, CronStore, SqlTaskStore,
    StoredCronOccurrence, StoredCronSchedule, StoredTask, TaskAdmission, TaskCheckpoint, TaskClaim,
    TaskLease, TaskSnapshot, TaskStore, TaskStoreError,
};
use kxed_task::{CronScheduleId, InstanceTrigger, TaskFuture, TaskId, TaskOutcome, TaskStatus};
use std::sync::atomic::{AtomicBool, AtomicU64, AtomicUsize, Ordering};
use std::sync::Arc;
use std::time::Duration;

mod confirmation;
mod cron;
mod cron_claim;
mod dispatcher;
mod graph;
mod isolation;
mod linked;
mod renewal;
mod scheduling;
mod shutdown;

struct FaultStore {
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
    finish_calls: AtomicUsize,
    lose_cron_registration_reply: AtomicBool,
    fail_cron_registration: AtomicBool,
    fail_cron_clock: AtomicBool,
    fail_clock_after_cron_cancel: AtomicBool,
    register_after_cron_cancel: std::sync::Mutex<Option<CronAdmission>>,
    advance_before_cron_cancel: std::sync::Mutex<Option<CronAdvance>>,
    lose_cron_advance_reply: AtomicBool,
    lose_child_reply: AtomicBool,
    hold_child_reply_millis: AtomicU64,
    lose_map_checkpoint_reply: AtomicBool,
    corrupt_finish: AtomicBool,
    corrupt_claim: AtomicBool,
    panic_claim: AtomicBool,
    claim_limit: AtomicUsize,
    delay_claim_reply_millis: AtomicU64,
    slow_claim_millis: AtomicU64,
    slow_release_millis: AtomicU64,
    fail_renewals: AtomicUsize,
    fail_claims: AtomicUsize,
    fail_cron_scans: AtomicUsize,
    claims_in_flight: AtomicUsize,
    max_claims_in_flight: AtomicUsize,
    inspections: std::sync::Mutex<std::collections::HashMap<TaskId, usize>>,
    graph_reads: std::sync::Mutex<Vec<(Option<u32>, usize)>>,
    graph_appends: std::sync::Mutex<Vec<usize>>,
    graph_pending_reads: AtomicUsize,
}

impl FaultStore {
    fn new(inner: SqlTaskStore) -> Arc<Self> {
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
            fail_cron_registration: AtomicBool::new(false),
            fail_cron_clock: AtomicBool::new(false),
            fail_clock_after_cron_cancel: AtomicBool::new(false),
            register_after_cron_cancel: std::sync::Mutex::new(None),
            advance_before_cron_cancel: std::sync::Mutex::new(None),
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
            fail_renewals: AtomicUsize::new(0),
            fail_claims: AtomicUsize::new(0),
            fail_cron_scans: AtomicUsize::new(0),
            claims_in_flight: AtomicUsize::new(0),
            max_claims_in_flight: AtomicUsize::new(0),
            inspections: std::sync::Mutex::new(std::collections::HashMap::new()),
            graph_reads: std::sync::Mutex::new(Vec::new()),
            graph_appends: std::sync::Mutex::new(Vec::new()),
            graph_pending_reads: AtomicUsize::new(0),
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
        self.inner.observe_lease(lease)
    }
    fn claim(
        &self,
        mut request: TaskClaim,
    ) -> TaskFuture<'_, Result<Vec<StoredTask>, TaskStoreError>> {
        request.limit = request.limit.min(self.claim_limit.load(Ordering::Acquire));
        Box::pin(async move {
            if self.corrupt_claim.load(Ordering::Acquire) {
                return Err(TaskStoreError::CorruptRecord);
            }
            assert!(
                !self.panic_claim.load(Ordering::Acquire),
                "injected claim panic"
            );
            if self
                .fail_claims
                .fetch_update(Ordering::AcqRel, Ordering::Acquire, |left| {
                    left.checked_sub(1)
                })
                .is_ok()
            {
                return Err(TaskStoreError::Unavailable);
            }
            let in_flight = self.claims_in_flight.fetch_add(1, Ordering::AcqRel) + 1;
            self.max_claims_in_flight
                .fetch_max(in_flight, Ordering::AcqRel);
            let slow = self.slow_claim_millis.load(Ordering::Acquire);
            tokio::time::sleep(Duration::from_millis(slow)).await;
            let records = self.inner.claim(request).await;
            self.claims_in_flight.fetch_sub(1, Ordering::AcqRel);
            let records = records?;
            if !records.is_empty() {
                let delay = self.delay_claim_reply_millis.swap(0, Ordering::AcqRel);
                tokio::time::sleep(Duration::from_millis(delay)).await;
            }
            Ok(records)
        })
    }
    fn renew(
        &self,
        lease: TaskLease,
        duration: Duration,
    ) -> TaskFuture<'_, Result<bool, TaskStoreError>> {
        let failing =
            self.fail_renewals
                .fetch_update(Ordering::AcqRel, Ordering::Acquire, |left| {
                    left.checked_sub(1)
                });
        match failing {
            Ok(_) => Box::pin(async { Err(TaskStoreError::Unavailable) }),
            Err(_) => self.inner.renew(lease, duration),
        }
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
        Box::pin(async move {
            self.finish_calls.fetch_add(1, Ordering::AcqRel);
            if self.corrupt_finish.load(Ordering::Acquire) {
                return Err(TaskStoreError::CorruptRecord);
            }
            if self.block_finish.load(Ordering::Acquire) {
                std::future::pending::<()>().await;
            }
            self.inner.finish(lease, status, result, retention).await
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
            let slow = self.slow_release_millis.load(Ordering::Acquire);
            tokio::time::sleep(Duration::from_millis(slow)).await;
            self.inner.release(lease).await
        })
    }
    fn prune(&self, limit: usize) -> TaskFuture<'_, Result<u64, TaskStoreError>> {
        self.inner.prune(limit)
    }
    fn health(&self) -> TaskFuture<'_, Result<(), TaskStoreError>> {
        self.inner.health()
    }
}

impl CronStore for FaultStore {
    fn clock_unix_millis(&self) -> TaskFuture<'_, Result<i64, TaskStoreError>> {
        if self.fail_cron_clock.swap(false, Ordering::AcqRel) {
            return Box::pin(async { Err(TaskStoreError::Unavailable) });
        }
        self.inner.clock_unix_millis()
    }
    fn register_cron(
        &self,
        schedule: CronAdmission,
    ) -> TaskFuture<'_, Result<StoredCronSchedule, TaskStoreError>> {
        Box::pin(async move {
            if self.fail_cron_registration.swap(false, Ordering::AcqRel) {
                return Err(TaskStoreError::Unavailable);
            }
            let record = self.inner.register_cron(schedule).await?;
            if self
                .lose_cron_registration_reply
                .swap(false, Ordering::AcqRel)
            {
                return Err(TaskStoreError::CronCommitUnknown(record.admission.id));
            }
            Ok(record)
        })
    }
    fn get_cron(
        &self,
        id: CronScheduleId,
    ) -> TaskFuture<'_, Result<Option<StoredCronSchedule>, TaskStoreError>> {
        self.inner.get_cron(id)
    }
    fn scan_cron(&self, request: CronScan) -> TaskFuture<'_, Result<CronDue, TaskStoreError>> {
        let failing =
            self.fail_cron_scans
                .fetch_update(Ordering::AcqRel, Ordering::Acquire, |left| {
                    left.checked_sub(1)
                });
        match failing {
            Ok(_) => Box::pin(async { Err(TaskStoreError::Unavailable) }),
            Err(_) => self.inner.scan_cron(request),
        }
    }
    fn advance_cron(&self, advance: CronAdvance) -> TaskFuture<'_, Result<bool, TaskStoreError>> {
        Box::pin(async move {
            let id = advance.id;
            let accepted = self.inner.advance_cron(advance).await?;
            if accepted && self.lose_cron_advance_reply.swap(false, Ordering::AcqRel) {
                return Err(TaskStoreError::CronCommitUnknown(id));
            }
            Ok(accepted)
        })
    }
    fn cancel_cron(
        &self,
        id: CronScheduleId,
        incarnation: [u8; 16],
        retention: Duration,
        actor: Actor,
    ) -> TaskFuture<'_, Result<bool, TaskStoreError>> {
        Box::pin(async move {
            let rival = self.advance_before_cron_cancel.lock().unwrap().take();
            if let Some(rival) = rival {
                assert!(self.inner.advance_cron(rival).await?);
            }
            let cancelled = self
                .inner
                .cancel_cron(id, incarnation, retention, actor)
                .await?;
            if self
                .fail_clock_after_cron_cancel
                .swap(false, Ordering::AcqRel)
            {
                self.fail_cron_clock.store(true, Ordering::Release);
            }
            let rival = self.register_after_cron_cancel.lock().unwrap().take();
            if let Some(rival) = rival {
                self.inner.register_cron(rival).await?;
            }
            Ok(cancelled)
        })
    }
    fn cron_occurrences(
        &self,
        query: CronOccurrenceQuery,
    ) -> TaskFuture<'_, Result<Vec<StoredCronOccurrence>, TaskStoreError>> {
        self.inner.cron_occurrences(query)
    }
}
