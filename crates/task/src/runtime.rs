use crate::capacity::{BytePool, CapacityPool};
use crate::entry::{Entry, StoredOutcome, WorkItem};
use crate::graph::GraphRoot;
use crate::idempotency::IdempotencyLedger;
use crate::metrics::TaskMetrics;
use crate::result_store::ResultLedger;
use crate::runtime::cron::CronRuntime;
use crate::{CancelOutcome, TaskId, TaskRouteAdapter, TaskSettings, TaskStatus, TaskSubmitError};
use bytes::Bytes;
use std::collections::HashMap;
use std::collections::VecDeque;
use std::sync::atomic::{AtomicBool, AtomicUsize};
use std::sync::{Arc, Mutex, RwLock, Weak};
use tokio::sync::Notify;
use tokio::time::Instant;

mod admission;
mod cleanup;
mod cron;
mod dispatch;
mod engine;
mod graph;
mod graph_worker;
mod metrics;
mod queues;
mod worker;
pub(crate) use admission::{admit_encoded_root, EncodedRoot};
pub(crate) use cron::{
    admit_occurrence, initial_occurrence, CronAdmissionDone, CronRecord, NewCronRecord,
};
pub(crate) use engine::run_scheduler;
use queues::{ReadyQueue, RetryQueue, ScheduledQueue};

pub(crate) enum Execution {
    Success(Bytes),
    Business(Bytes),
    Reduce(Bytes),
    ResultTooLarge,
    Codec,
}

pub(crate) struct RuntimeShared {
    pub settings: Arc<TaskSettings>,
    pub ready_pool: CapacityPool,
    pub scheduled_pool: CapacityPool,
    pub result_pool: CapacityPool,
    pub idempotency: Arc<IdempotencyLedger>,
    pub cron: Arc<CronRuntime>,
    pub graph_child_payload_pool: CapacityPool,
    pub graph_child_result_pool: CapacityPool,
    pub graph_bytes_pool: BytePool,
    pub notify: Notify,
    pub idle: Arc<Notify>,
    pub inflight: Arc<AtomicUsize>,
    pub external_open: AtomicBool,
    pub draining: AtomicBool,
    pub stopping: AtomicBool,
    pub done: AtomicBool,
    pub done_notify: Notify,
    pub admission: RwLock<()>,
    ready: Mutex<ReadyQueue>,
    scheduled: Mutex<ScheduledQueue>,
    retry: Mutex<RetryQueue>,
    running: Mutex<HashMap<TaskId, Arc<Entry>>>,
    linked: Mutex<Vec<Arc<Entry>>>,
    entries: Mutex<HashMap<TaskId, Weak<Entry>>>,
    ledger: Mutex<ResultLedger>,
    graphs: Mutex<HashMap<TaskId, Arc<GraphRoot>>>,
    graph_order: Mutex<VecDeque<TaskId>>,
    pub adapter: Arc<dyn TaskRouteAdapter>,
    pub metrics: TaskMetrics,
}

impl RuntimeShared {
    pub fn new(settings: Arc<TaskSettings>, adapter: Arc<dyn TaskRouteAdapter>) -> Arc<Self> {
        Arc::new(Self {
            ready_pool: CapacityPool::new(settings.ready_items, settings.ready_bytes),
            scheduled_pool: CapacityPool::new(settings.scheduled_items, settings.scheduled_bytes),
            result_pool: CapacityPool::new(settings.result_items, settings.result_bytes),
            idempotency: IdempotencyLedger::new(
                settings.idempotency_items,
                settings.idempotency_key_bytes,
            ),
            cron: CronRuntime::new(
                settings.cron_schedules,
                settings.cron_occurrences,
                settings.scheduled_bytes,
            ),
            graph_child_payload_pool: CapacityPool::new(
                settings.graph_child_items,
                settings.graph_child_payload_bytes,
            ),
            graph_child_result_pool: CapacityPool::new(
                settings.graph_child_result_items,
                settings.graph_child_result_bytes,
            ),
            graph_bytes_pool: BytePool::new(settings.graph_total_bytes),
            settings,
            notify: Notify::new(),
            idle: Arc::new(Notify::new()),
            inflight: Arc::new(AtomicUsize::new(0)),
            external_open: AtomicBool::new(true),
            draining: AtomicBool::new(false),
            stopping: AtomicBool::new(false),
            done: AtomicBool::new(false),
            done_notify: Notify::new(),
            admission: RwLock::new(()),
            ready: Mutex::new(ReadyQueue::default()),
            scheduled: Mutex::new(ScheduledQueue::default()),
            retry: Mutex::new(RetryQueue::default()),
            running: Mutex::new(HashMap::new()),
            linked: Mutex::new(Vec::new()),
            entries: Mutex::new(HashMap::new()),
            ledger: Mutex::new(ResultLedger::new()),
            graphs: Mutex::new(HashMap::new()),
            graph_order: Mutex::new(VecDeque::new()),
            adapter,
            metrics: TaskMetrics::default(),
        })
    }

    pub fn register(&self, entry: &Arc<Entry>) -> Result<(), TaskSubmitError> {
        if !self
            .external_open
            .load(std::sync::atomic::Ordering::Acquire)
            || self.done.load(std::sync::atomic::Ordering::Acquire)
        {
            return Err(TaskSubmitError::Closed);
        }
        let mut entries = self
            .entries
            .lock()
            .unwrap_or_else(|error| error.into_inner());
        if entries.contains_key(&entry.id) {
            return Err(TaskSubmitError::IdempotencyConflict);
        }
        entries.insert(entry.id, Arc::downgrade(entry));
        drop(entries);
        if entry.linked_cancellation().is_some() {
            self.linked
                .lock()
                .unwrap_or_else(|error| error.into_inner())
                .push(entry.clone());
            self.notify.notify_one();
        }
        Ok(())
    }

    pub(super) fn take_linked(&self) -> Vec<Arc<Entry>> {
        std::mem::take(
            &mut *self
                .linked
                .lock()
                .unwrap_or_else(|error| error.into_inner()),
        )
    }

    pub fn lookup(&self, id: TaskId) -> Option<Arc<Entry>> {
        let mut entries = self
            .entries
            .lock()
            .unwrap_or_else(|error| error.into_inner());
        let entry = entries.get(&id)?.upgrade();
        if entry.is_none() {
            entries.remove(&id);
        }
        entry
    }

    pub fn push_ready(&self, entry: Arc<Entry>) {
        self.ready
            .lock()
            .unwrap_or_else(|error| error.into_inner())
            .push(entry);
        self.notify.notify_one();
    }

    pub fn push_scheduled(&self, due: Instant, entry: Arc<Entry>) {
        self.scheduled
            .lock()
            .unwrap_or_else(|error| error.into_inner())
            .push(due, entry);
        self.notify.notify_one();
    }

    pub fn push_retry(&self, due: Instant, entry: Arc<Entry>) {
        self.retry
            .lock()
            .unwrap_or_else(|error| error.into_inner())
            .push(due, entry);
        self.notify.notify_one();
    }

    pub fn cancel(&self, entry: &Arc<Entry>) -> CancelOutcome {
        let Some((_, wire)) =
            ResultLedger::prepare(entry, TaskStatus::Cancelled, StoredOutcome::Cancelled)
        else {
            return CancelOutcome::TooLate {
                status: entry.status(),
            };
        };
        let (outcome, retention) = self
            .ledger
            .lock()
            .unwrap_or_else(|error| error.into_inner())
            .cancel(entry.clone(), wire, self.settings.result_ttl);
        if let Some(retention) = retention {
            self.idempotency
                .mark_terminal(entry.id, retention.generation, retention.expires);
        }
        self.metrics
            .record_cancel(matches!(outcome, CancelOutcome::TooLate { .. }));
        self.remove_waiting(entry.id);
        self.notify.notify_one();
        outcome
    }

    pub fn finish(&self, entry: Arc<Entry>, status: TaskStatus, outcome: StoredOutcome) -> bool {
        let Some((status, wire)) = ResultLedger::prepare(&entry, status, outcome) else {
            self.metrics.record_ignored(0);
            return false;
        };
        let retention = self
            .ledger
            .lock()
            .unwrap_or_else(|error| error.into_inner())
            .finish(entry.clone(), status, wire, self.settings.result_ttl);
        let Some(retention) = retention else {
            self.metrics.record_ignored(1);
            return false;
        };
        self.idempotency
            .mark_terminal(entry.id, retention.generation, retention.expires);
        self.metrics.record_terminal(entry.mode, status);
        true
    }

    fn remove_waiting(&self, id: TaskId) {
        self.ready
            .lock()
            .unwrap_or_else(|error| error.into_inner())
            .remove(id);
        self.scheduled
            .lock()
            .unwrap_or_else(|error| error.into_inner())
            .remove(id);
        self.retry
            .lock()
            .unwrap_or_else(|error| error.into_inner())
            .remove(id);
    }

    pub(super) fn pop_ready(&self) -> Option<(Arc<Entry>, WorkItem)> {
        self.ready
            .lock()
            .unwrap_or_else(|error| error.into_inner())
            .pop()
    }

    pub(super) fn pop_due(&self, now: Instant) -> Option<(Arc<Entry>, WorkItem)> {
        self.scheduled
            .lock()
            .unwrap_or_else(|error| error.into_inner())
            .pop_due(now)
    }

    pub(super) fn promote_retries(&self, now: Instant) {
        let ready = self
            .retry
            .lock()
            .unwrap_or_else(|error| error.into_inner())
            .promote_due(now);
        for entry in ready {
            self.push_ready(entry);
        }
    }

    pub(super) fn expire_ready_deadlines(&self, now: Instant) {
        let entries = self
            .ready
            .lock()
            .unwrap_or_else(|error| error.into_inner())
            .expire_due(now);
        for entry in entries {
            self.finish(
                entry,
                TaskStatus::DeadlineExceeded,
                StoredOutcome::DeadlineExceeded,
            );
        }
    }

    pub(super) fn start_running(&self, entry: Arc<Entry>) {
        self.metrics.record_started(entry.mode, &entry.origin);
        self.running
            .lock()
            .unwrap_or_else(|error| error.into_inner())
            .insert(entry.id, entry);
    }

    pub(super) fn stop_running(&self, id: TaskId) {
        self.running
            .lock()
            .unwrap_or_else(|error| error.into_inner())
            .remove(&id);
    }

    pub(super) fn next_timer(
        &self,
        include_scheduled: bool,
        include_cron: bool,
    ) -> Option<Instant> {
        let scheduled = include_scheduled
            .then(|| {
                self.scheduled
                    .lock()
                    .unwrap_or_else(|error| error.into_inner())
                    .next_due()
            })
            .flatten();
        let ready = self
            .ready
            .lock()
            .unwrap_or_else(|error| error.into_inner())
            .next_deadline();
        let retry = self
            .retry
            .lock()
            .unwrap_or_else(|error| error.into_inner())
            .next_due();
        let result = self
            .ledger
            .lock()
            .unwrap_or_else(|error| error.into_inner())
            .next_expiry();
        let graph = self.next_graph_timer();
        let cron = include_cron.then(|| self.cron.next_due()).flatten();
        [scheduled, ready, retry, result, graph, cron]
            .into_iter()
            .flatten()
            .min()
    }
}
