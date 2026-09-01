use crate::capacity::{ByteLease, BytePool};
use crate::cron::{CronOccurrenceId, CronScheduleId};
use crate::entry::Entry;
use crate::registry::ErasedRunner;
use crate::{CronCancelOutcome, TaskId, TaskOptions};
use bytes::Bytes;
use std::any::TypeId;
use std::collections::{HashMap, VecDeque};
use std::sync::atomic::AtomicBool;
use std::sync::{Arc, Mutex, Weak};
use std::time::SystemTime;
use tokio::sync::{Notify, OwnedSemaphorePermit, Semaphore};
use tokio::time::Instant;

mod admission;
mod record;
pub(crate) use admission::admit_occurrence;
pub(crate) use record::initial_occurrence;

const SEEN_LIMIT: usize = 8;

pub(crate) struct CronRuntime {
    state: Mutex<CronRuntimeState>,
    schedule_slots: Arc<Semaphore>,
    template_bytes: BytePool,
    occurrence_slots: Arc<Semaphore>,
}

#[derive(Default)]
struct CronRuntimeState {
    schedules: HashMap<CronScheduleId, Arc<CronRecord>>,
    occurrences: HashMap<TaskId, OccurrenceOwnership>,
}

struct OccurrenceOwnership {
    record: Weak<CronRecord>,
    _slot: OwnedSemaphorePermit,
}

pub(crate) struct CronRecord {
    pub id: CronScheduleId,
    pub kind: u16,
    pub identity: &'static str,
    pub version: u32,
    pub type_id: TypeId,
    cancelled: AtomicBool,
    cancel_notify: Notify,
    state: Mutex<CronRecordState>,
}

struct CronRecordState {
    active: bool,
    admitting: bool,
    schedule: cron::Schedule,
    next_system: Option<SystemTime>,
    next_due: Option<Instant>,
    template: Option<CronTemplate>,
    seen: VecDeque<CronOccurrenceId>,
    occurrences: VecDeque<OccurrenceRef>,
}

struct CronTemplate {
    payload: Bytes,
    runner: Arc<dyn ErasedRunner>,
    options: TaskOptions,
    _slot: OwnedSemaphorePermit,
    _payload_lease: ByteLease,
}

#[derive(Clone, Copy)]
pub(crate) struct OccurrenceRef {
    pub id: CronOccurrenceId,
    pub task_id: TaskId,
}

pub(crate) struct NewCronRecord {
    pub id: CronScheduleId,
    pub kind: u16,
    pub identity: &'static str,
    pub version: u32,
    pub type_id: TypeId,
    pub schedule: cron::Schedule,
    pub next_system: SystemTime,
    pub next_due: Instant,
    pub payload: Bytes,
    pub runner: Arc<dyn ErasedRunner>,
    pub options: TaskOptions,
    pub slot: OwnedSemaphorePermit,
    pub payload_lease: ByteLease,
}

pub(crate) struct CronPending {
    record: Arc<CronRecord>,
    occurrence_id: CronOccurrenceId,
    scheduled: SystemTime,
    payload: Bytes,
    runner: Arc<dyn ErasedRunner>,
    options: TaskOptions,
}

pub(crate) enum CronAdmissionDone {
    Accepted,
    Retry,
}

impl CronRuntime {
    pub fn new(schedules: usize, occurrences: usize, template_bytes: usize) -> Arc<Self> {
        Arc::new(Self {
            state: Mutex::new(CronRuntimeState::default()),
            schedule_slots: Arc::new(Semaphore::new(schedules)),
            template_bytes: BytePool::new(template_bytes),
            occurrence_slots: Arc::new(Semaphore::new(occurrences)),
        })
    }

    pub fn active_schedules(&self) -> usize {
        self.state
            .lock()
            .unwrap_or_else(|error| error.into_inner())
            .schedules
            .len()
    }

    pub fn active_occurrences(&self) -> usize {
        self.state
            .lock()
            .unwrap_or_else(|error| error.into_inner())
            .occurrences
            .len()
    }

    pub async fn acquire_schedule(
        &self,
        bytes: usize,
    ) -> Option<(OwnedSemaphorePermit, ByteLease)> {
        if !self.template_bytes.accepts(bytes) {
            return None;
        }
        let slot = self.schedule_slots.clone().acquire_owned().await.ok()?;
        let bytes = self.template_bytes.acquire(bytes).await.ok()?;
        Some((slot, bytes))
    }

    pub fn insert(&self, new: NewCronRecord) -> Arc<CronRecord> {
        let record = Arc::new(CronRecord {
            id: new.id,
            kind: new.kind,
            identity: new.identity,
            version: new.version,
            type_id: new.type_id,
            cancelled: AtomicBool::new(false),
            cancel_notify: Notify::new(),
            state: Mutex::new(CronRecordState {
                active: true,
                admitting: false,
                schedule: new.schedule,
                next_system: Some(new.next_system),
                next_due: Some(new.next_due),
                template: Some(CronTemplate {
                    payload: new.payload,
                    runner: new.runner,
                    options: new.options,
                    _slot: new.slot,
                    _payload_lease: new.payload_lease,
                }),
                seen: VecDeque::with_capacity(SEEN_LIMIT),
                occurrences: VecDeque::new(),
            }),
        });
        self.lock().schedules.insert(new.id, record.clone());
        record
    }

    pub fn lookup(&self, id: CronScheduleId) -> Option<Arc<CronRecord>> {
        self.lock().schedules.get(&id).cloned()
    }

    pub fn cancel(&self, id: CronScheduleId) -> Option<CronCancelOutcome> {
        let mut state = self.lock();
        let record = state.schedules.get(&id)?.clone();
        let outcome = if record.cancel() {
            CronCancelOutcome::Cancelled
        } else {
            CronCancelOutcome::AlreadyCancelled
        };
        if record.removable() {
            state.schedules.remove(&id);
        }
        Some(outcome)
    }

    pub fn next_due(&self) -> Option<Instant> {
        self.lock()
            .schedules
            .values()
            .filter_map(|record| record.due())
            .min()
    }

    pub fn take_due(&self, now: Instant) -> Option<CronPending> {
        let state = self.lock();
        let record = state
            .schedules
            .values()
            .filter_map(|record| record.due().map(|due| (due, record)))
            .filter(|(due, _)| *due <= now)
            .min_by_key(|(due, _)| *due)?
            .1
            .clone();
        drop(state);
        record.take_due()
    }

    pub fn remove_occurrence(&self, task_id: TaskId) {
        let mut state = self.lock();
        let ownership = state.occurrences.remove(&task_id);
        if let Some(record) = ownership.and_then(|item| item.record.upgrade()) {
            record.remove_occurrence(task_id);
            if record.removable() {
                state.schedules.remove(&record.id);
            }
        }
    }

    pub fn close(&self) {
        let mut state = self.lock();
        state.schedules.retain(|_, record| {
            record.cancel();
            !record.removable()
        });
    }

    pub fn clear(&self) {
        let mut state = self.lock();
        for record in state.schedules.values() {
            record.cancel();
        }
        state.occurrences.clear();
        state.schedules.clear();
    }

    /// 返回 `true` 表示 occurrence 被正常接纳（cursor 已推进），`false` 表示提交时撞上
    /// 并发状态竞态，走 `retain_failed_admission` 的永久 kill 分支。
    fn publish(
        &self,
        pending: &CronPending,
        entry: &Arc<Entry>,
        slot: OwnedSemaphorePermit,
    ) -> bool {
        let mut state = self.lock();
        if state.occurrences.contains_key(&entry.id) {
            return true;
        }
        let committed = pending.record.commit(pending, entry.id);
        if !committed {
            pending.record.retain_failed_admission(pending, entry.id);
        }
        state.occurrences.insert(
            entry.id,
            OccurrenceOwnership {
                record: Arc::downgrade(&pending.record),
                _slot: slot,
            },
        );
        committed
    }

    fn abandon(&self, record: &Arc<CronRecord>) {
        record.abandon();
        let mut state = self.lock();
        if record.removable() {
            state.schedules.remove(&record.id);
        }
    }

    fn lock(&self) -> std::sync::MutexGuard<'_, CronRuntimeState> {
        self.state.lock().unwrap_or_else(|error| error.into_inner())
    }
}

/// 外部集成测试驱动真实 cron 触发依赖真实 `SystemTime`，无法确定性地区分
/// 「推进到下一个 due instant」与「原地重试同一个 occurrence」。这里直接构造
/// `CronRecordState` 验证 `skip_admission` / `reject_admission` 的状态迁移。
#[cfg(test)]
mod tests {
    use super::*;

    fn deterministic_record(next_system: SystemTime, next_due: Instant) -> CronRecord {
        CronRecord {
            id: CronScheduleId::from_bytes([0; 16]),
            kind: 1,
            identity: "test.cron.record",
            version: 1,
            type_id: TypeId::of::<()>(),
            cancelled: AtomicBool::new(false),
            cancel_notify: Notify::new(),
            state: Mutex::new(CronRecordState {
                active: true,
                admitting: true,
                schedule: crate::CronSchedule::parse("* * * * * * *")
                    .unwrap()
                    .compiled(),
                next_system: Some(next_system),
                next_due: Some(next_due),
                template: None,
                seen: VecDeque::new(),
                occurrences: VecDeque::new(),
            }),
        }
    }

    #[test]
    fn skip_admission_advances_cursor_without_deactivating() {
        let scheduled = SystemTime::now();
        let due = Instant::now();
        let record = deterministic_record(scheduled, due);

        record.skip_admission(scheduled);

        let state = record.state.lock().unwrap();
        assert!(state.active, "transient failure must not kill the schedule");
        assert!(!state.admitting);
        assert_ne!(
            state.next_system,
            Some(scheduled),
            "cursor must move past the failed occurrence, not retry it"
        );
        assert_ne!(state.next_due, Some(due));
    }

    #[test]
    fn reject_admission_deactivates_and_clears_cursor() {
        let scheduled = SystemTime::now();
        let due = Instant::now();
        let record = deterministic_record(scheduled, due);

        record.reject_admission();

        let state = record.state.lock().unwrap();
        assert!(!state.active, "permanent failure must kill the schedule");
        assert!(!state.admitting);
        assert_eq!(state.next_system, None);
        assert_eq!(state.next_due, None);
    }
}
