use super::epoch;
use super::{CronPending, CronRecord, CronRuntime};
use crate::task::entry::Entry;
use crate::task::TaskId;
use std::sync::{Arc, Weak};
use tokio::sync::OwnedSemaphorePermit;

pub(super) struct OccurrenceOwnership {
    record: Weak<CronRecord>,
    _slot: OwnedSemaphorePermit,
}

impl CronRuntime {
    pub fn active_occurrences(&self) -> usize {
        self.state
            .lock()
            .unwrap_or_else(|error| error.into_inner())
            .occurrences
            .len()
    }

    pub fn remove_occurrence(&self, task_id: TaskId) {
        let mut state = self.lock();
        let ownership = state.occurrences.remove(&task_id);
        if let Some(record) = ownership.and_then(|item| item.record.upgrade()) {
            record.remove_occurrence(task_id);
            // 同 ID 槽位可能已被更高代次的计划复用，仅当槽位仍指向当前 record 时才移除。
            let stale = record.removable()
                && state
                    .schedules
                    .get(&record.id)
                    .is_some_and(|current| Arc::ptr_eq(current, &record));
            if stale {
                state.schedules.remove(&record.id);
            }
        }
    }

    /// 返回 `true` 表示 occurrence 已正常接纳并推进游标，`false` 表示提交时命中并发状态竞态并转入 `retain_failed_admission`。
    pub(super) fn publish(
        &self,
        pending: &CronPending,
        entry: &Arc<Entry>,
        slot: OwnedSemaphorePermit,
    ) -> bool {
        let mut state = self.lock();
        if state.occurrences.contains_key(&entry.id) {
            pending.record.skip_admission(pending.scheduled);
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

    pub(super) fn abandon(&self, record: &Arc<CronRecord>) {
        record.abandon();
        let mut state = self.lock();
        let stale = record.removable()
            && state
                .schedules
                .get(&record.id)
                .is_some_and(|current| Arc::ptr_eq(current, record));
        if stale {
            state.schedules.remove(&record.id);
        }
    }

    pub(super) fn lock(&self) -> epoch::Tracked<'_, super::CronRuntimeState> {
        epoch::Tracked::new(
            self.state.lock().unwrap_or_else(|error| error.into_inner()),
            &self.scan,
        )
    }
}
