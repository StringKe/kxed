use super::{CronPending, CronRecord, OccurrenceRef, SEEN_LIMIT};
use crate::cron::CronOccurrenceId;
use crate::TaskId;
use chrono::{DateTime, Utc};
use std::sync::atomic::Ordering;
use std::sync::Arc;
use std::time::{SystemTime, UNIX_EPOCH};
use tokio::time::Instant;

impl CronRecord {
    pub(super) fn due(&self) -> Option<Instant> {
        let state = self.lock();
        (state.active && !state.admitting)
            .then_some(state.next_due)
            .flatten()
    }

    pub(super) fn take_due(self: &Arc<Self>) -> Option<CronPending> {
        let mut state = self.lock();
        if !state.active || state.admitting {
            return None;
        }
        let scheduled = state.next_system?;
        let template = state.template.as_ref()?;
        let payload = template.payload.clone();
        let runner = template.runner.clone();
        let options = template.options.clone();
        let millis = unix_millis(scheduled)?;
        state.admitting = true;
        Some(CronPending {
            record: self.clone(),
            occurrence_id: CronOccurrenceId::new(self.id, millis),
            scheduled,
            payload,
            runner,
            options,
        })
    }

    pub(super) fn commit(&self, pending: &CronPending, task_id: TaskId) -> bool {
        let mut state = self.lock();
        if !state.admitting || state.next_system != Some(pending.scheduled) {
            return false;
        }
        let next = next_after(&state.schedule, pending.scheduled);
        state.next_due = next.and_then(|next| {
            let delay = next.duration_since(pending.scheduled).ok()?;
            state.next_due?.checked_add(delay)
        });
        state.next_system = next;
        state.admitting = false;
        state.seen.push_back(pending.occurrence_id);
        if state.seen.len() > SEEN_LIMIT {
            state.seen.pop_front();
        }
        state.occurrences.push_back(OccurrenceRef {
            id: pending.occurrence_id,
            task_id,
        });
        true
    }

    pub(super) fn retain_failed_admission(&self, pending: &CronPending, task_id: TaskId) {
        let mut state = self.lock();
        deactivate(&mut state);
        if !state
            .occurrences
            .iter()
            .any(|occurrence| occurrence.id == pending.occurrence_id)
        {
            state.seen.push_back(pending.occurrence_id);
            if state.seen.len() > SEEN_LIMIT {
                state.seen.pop_front();
            }
            state.occurrences.push_back(OccurrenceRef {
                id: pending.occurrence_id,
                task_id,
            });
        }
        drop(state);
        self.cancelled.store(true, Ordering::Release);
        self.cancel_notify.notify_waiters();
    }

    /// 永久性 admission 错误（契约不存在、参数非法等重试无法自愈）：整条 schedule 停用，
    /// 与 `retain_failed_admission` 的 kill 语义一致，但没有已创建的 occurrence 需要记账。
    pub(super) fn reject_admission(&self) {
        let mut state = self.lock();
        deactivate(&mut state);
        drop(state);
        self.cancelled.store(true, Ordering::Release);
        self.cancel_notify.notify_waiters();
    }

    /// 瞬时性 admission 错误（队列满、admission 超时等）：放弃这一次 occurrence，
    /// 把 cursor 推进到下一个 due instant，schedule 保持 active 以便下次自然重试。
    pub(super) fn skip_admission(&self, scheduled: SystemTime) {
        let mut state = self.lock();
        if !state.admitting || state.next_system != Some(scheduled) {
            return;
        }
        let next = next_after(&state.schedule, scheduled);
        state.next_due = next.and_then(|next| {
            let delay = next.duration_since(scheduled).ok()?;
            state.next_due?.checked_add(delay)
        });
        state.next_system = next;
        state.admitting = false;
    }

    pub(super) fn cancel(&self) -> bool {
        let mut state = self.lock();
        if !state.active {
            return false;
        }
        state.active = false;
        state.template.take();
        drop(state);
        self.cancelled.store(true, Ordering::Release);
        self.cancel_notify.notify_waiters();
        true
    }

    pub fn occurrences(&self) -> Vec<OccurrenceRef> {
        self.lock().occurrences.iter().copied().collect()
    }

    pub(super) fn remove_occurrence(&self, task_id: TaskId) {
        self.lock()
            .occurrences
            .retain(|occurrence| occurrence.task_id != task_id);
    }

    pub(super) fn abandon(&self) {
        self.lock().admitting = false;
    }

    pub(super) fn removable(&self) -> bool {
        let state = self.lock();
        !state.active && !state.admitting && state.occurrences.is_empty()
    }

    pub(super) async fn cancelled(&self) {
        loop {
            let notified = self.cancel_notify.notified();
            if self.cancelled.load(Ordering::Acquire) {
                return;
            }
            notified.await;
        }
    }

    fn lock(&self) -> std::sync::MutexGuard<'_, super::CronRecordState> {
        self.state.lock().unwrap_or_else(|error| error.into_inner())
    }
}

/// `retain_failed_admission` 与 `reject_admission` 共用的永久停用状态迁移。
fn deactivate(state: &mut super::CronRecordState) {
    state.active = false;
    state.admitting = false;
    state.next_system = None;
    state.next_due = None;
    state.template.take();
}

fn next_after(schedule: &cron::Schedule, after: SystemTime) -> Option<SystemTime> {
    let after: DateTime<Utc> = after.into();
    schedule.after(&after).next().map(Into::into)
}

pub(crate) fn initial_occurrence(schedule: &cron::Schedule) -> Option<(SystemTime, Instant)> {
    let now = SystemTime::now();
    let next = next_after(schedule, now)?;
    let delay = next.duration_since(now).ok()?;
    Some((next, Instant::now().checked_add(delay)?))
}

fn unix_millis(time: SystemTime) -> Option<i64> {
    let millis = time.duration_since(UNIX_EPOCH).ok()?.as_millis();
    i64::try_from(millis).ok()
}
