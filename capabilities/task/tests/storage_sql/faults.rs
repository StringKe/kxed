use super::service_support::{options, settled, until, Host, Probe};
use super::support::DatabaseFixture;
use bytes::Bytes;
use kxed_task::storage::{
    CronAdmission, CronAdvance, CronDue, CronOccurrenceQuery, CronScan, CronStore, SqlTaskStore,
    StoredCronOccurrence, StoredCronSchedule, StoredTask, TaskAdmission, TaskCheckpoint, TaskClaim,
    TaskLease, TaskSnapshot, TaskStore, TaskStoreError,
};
use kxed_task::{
    CronScheduleId, InstanceTrigger, TaskControlError, TaskFuture, TaskId, TaskOutcome, TaskStatus,
    TaskSubmitError,
};
use std::sync::atomic::{AtomicBool, AtomicU64, AtomicUsize, Ordering};
use std::sync::Arc;
use std::time::Duration;

mod cron;
mod graph;
mod linked;
mod scheduling;

struct FaultStore {
    inner: SqlTaskStore,
    lose_admission_reply: AtomicBool,
    hold_admission_reply: AtomicBool,
    drop_admission: AtomicBool,
    admitted: std::sync::Mutex<Option<TaskId>>,
    block_cancel: AtomicBool,
    lose_cancel_reply: AtomicBool,
    cancel_calls: AtomicUsize,
    block_finish: AtomicBool,
    finish_calls: AtomicUsize,
    lose_cron_registration_reply: AtomicBool,
    lose_cron_advance_reply: AtomicBool,
    lose_child_reply: AtomicBool,
    hold_child_reply_millis: AtomicU64,
    lose_map_checkpoint_reply: AtomicBool,
    corrupt_finish: AtomicBool,
    claim_limit: AtomicUsize,
    delay_claim_reply_millis: AtomicU64,
    slow_claim_millis: AtomicU64,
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
            lose_cancel_reply: AtomicBool::new(false),
            cancel_calls: AtomicUsize::new(0),
            block_finish: AtomicBool::new(false),
            finish_calls: AtomicUsize::new(0),
            lose_cron_registration_reply: AtomicBool::new(false),
            lose_cron_advance_reply: AtomicBool::new(false),
            lose_child_reply: AtomicBool::new(false),
            hold_child_reply_millis: AtomicU64::new(0),
            lose_map_checkpoint_reply: AtomicBool::new(false),
            corrupt_finish: AtomicBool::new(false),
            claim_limit: AtomicUsize::new(usize::MAX),
            delay_claim_reply_millis: AtomicU64::new(0),
            slow_claim_millis: AtomicU64::new(0),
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
    ) -> TaskFuture<'_, Result<Option<TaskStatus>, TaskStoreError>> {
        Box::pin(async move {
            self.cancel_calls.fetch_add(1, Ordering::AcqRel);
            if self.block_cancel.load(Ordering::Acquire) {
                return Err(TaskStoreError::Unavailable);
            }
            let status = self.inner.cancel(id, result, retention).await?;
            if self.lose_cancel_reply.swap(false, Ordering::AcqRel) {
                return Err(TaskStoreError::CommitUnknown(id));
            }
            Ok(status)
        })
    }
    fn release(&self, lease: TaskLease) -> TaskFuture<'_, Result<bool, TaskStoreError>> {
        self.inner.release(lease)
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
        self.inner.clock_unix_millis()
    }
    fn register_cron(
        &self,
        schedule: CronAdmission,
    ) -> TaskFuture<'_, Result<StoredCronSchedule, TaskStoreError>> {
        Box::pin(async move {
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
        self.inner.scan_cron(request)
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
    ) -> TaskFuture<'_, Result<bool, TaskStoreError>> {
        self.inner.cancel_cron(id, incarnation, retention)
    }
    fn cron_occurrences(
        &self,
        query: CronOccurrenceQuery,
    ) -> TaskFuture<'_, Result<Vec<StoredCronOccurrence>, TaskStoreError>> {
        self.inner.cron_occurrences(query)
    }
}

#[tokio::test]
async fn an_unknown_admission_reply_keeps_the_durable_identifier_queryable() {
    let fixture = DatabaseFixture::new().await;
    let store = FaultStore::new(fixture.store.clone());
    store.lose_admission_reply.store(true, Ordering::Release);
    let host = Host::new(store, 1).await;
    let error = host
        .service
        .submit(
            Probe {
                wait: false,
                failures: 0,
            },
            InstanceTrigger::Now,
            options(),
        )
        .await
        .unwrap_err();
    let TaskSubmitError::Storage(TaskStoreError::CommitUnknown(id)) = error else {
        panic!("{error}");
    };
    let task = host.service.lookup::<Probe>(id).await.unwrap();
    let result = tokio::time::timeout(Duration::from_secs(5), settled(&task))
        .await
        .unwrap()
        .unwrap();
    assert_eq!(result.as_ref(), &TaskOutcome::Succeeded((1, 0)));
    assert!(Arc::ptr_eq(&result, &task.clone().result().await.unwrap()));
    assert_eq!(host.state.finished.load(Ordering::Acquire), 1);
    host.service.shutdown().await.unwrap();
}

#[tokio::test]
async fn result_and_drain_wait_for_database_confirmation_while_renewing_the_lease() {
    let fixture = DatabaseFixture::new().await;
    let store = FaultStore::new(fixture.store.clone());
    store.block_finish.store(true, Ordering::Release);
    let host = Host::new(store.clone(), 1).await;
    let task = host
        .service
        .submit(
            Probe {
                wait: false,
                failures: 0,
            },
            InstanceTrigger::Now,
            options(),
        )
        .await
        .unwrap();
    until(|| store.finish_calls.load(Ordering::Acquire) > 0).await;
    assert_eq!(task.status().await.unwrap(), TaskStatus::Running);
    assert!(
        tokio::time::timeout(Duration::from_millis(50), task.result())
            .await
            .is_err()
    );
    assert_eq!(
        host.service.drain_for(Duration::from_millis(50)).await,
        Err(TaskControlError::Timeout)
    );
    tokio::time::sleep(Duration::from_millis(1800)).await;
    assert_eq!(task.status().await.unwrap(), TaskStatus::Running);
    store.block_finish.store(false, Ordering::Release);
    let metrics = host.service.render_metrics();
    assert!(metrics.contains("kxed_task_storage_errors_total{operation=\"finish\"}"));
    assert!(!metrics.contains("kxed_task_storage_errors_total{operation=\"finish\"} 0\n"));
    assert_eq!(
        tokio::time::timeout(Duration::from_secs(5), settled(&task))
            .await
            .unwrap()
            .unwrap()
            .as_ref(),
        &TaskOutcome::Succeeded((1, 0))
    );
    host.service
        .drain_for(Duration::from_secs(2))
        .await
        .unwrap();
    assert_eq!(host.state.finished.load(Ordering::Acquire), 1);
    host.service.shutdown().await.unwrap();
}
