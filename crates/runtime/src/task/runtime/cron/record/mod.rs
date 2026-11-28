use super::epoch::Tracked;
use super::{CronPending, CronRecord, OccurrenceRef, SEEN_LIMIT};
use crate::task::cron::CronOccurrenceId;
use crate::task::TaskId;
use schedule::{advance_cursor, latest_due};
use std::sync::atomic::Ordering;
use std::sync::Arc;
use std::time::SystemTime;
use tokio::time::Instant;

mod schedule;
mod transfer;

pub(crate) use schedule::initial_occurrence;
pub(super) use schedule::{system_time_from_millis, unix_ms};

/// 归属不可得或容量不足时的退避步长，兼顾隔离期间抑制空转与恢复后快速重新参与调度。
const RETRY_BACKOFF: std::time::Duration = std::time::Duration::from_millis(250);

impl CronRecord {
    pub(super) fn due(&self) -> Option<Instant> {
        // 存疑记录在完成对端确认前暂不进入主循环定时器，避免对已到期的时刻高频空转唤醒。
        if self.is_suspect() {
            return None;
        }
        let state = self.lock();
        if !state.active || state.admitting {
            return None;
        }
        let due = state.next_due?;
        Some(match state.retry_after {
            Some(retry) if retry > due => retry,
            _ => due,
        })
    }

    /// `Unavailable` 分支专用：不动 cursor，只把这条 record 的下一次扫描推后。
    pub(super) fn defer_for_placement(&self, now: Instant) {
        let mut state = self.lock();
        state.retry_after = now.checked_add(RETRY_BACKOFF);
    }

    /// 容量类瞬时失败：释放 `admitting` 门并退避重试而不推进 cursor；重试时若有更晚到期项则由 `merge_backlog` 合并。
    pub(super) fn hold_for_capacity(&self, scheduled: SystemTime, now: Instant) {
        let mut state = self.lock();
        if !state.admitting || state.next_system != Some(scheduled) {
            return;
        }
        state.admitting = false;
        state.retry_after = now.checked_add(RETRY_BACKOFF);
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
        let millis = unix_ms(scheduled)?;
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
        advance_cursor(&mut state, pending.scheduled);
        state.admitting = false;
        // revision 会并进对端交接来的值，饱和而非溢出：溢出会在调度器主循环里 panic。
        state.revision = state.revision.saturating_add(1);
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

    /// 永久性准入错误：直接停用整条 schedule 并广播取消通知，无需登记未创建的 occurrence。
    pub(super) fn reject_admission(&self) {
        let mut state = self.lock();
        deactivate(&mut state);
        drop(state);
        self.cancelled.store(true, Ordering::Release);
        self.cancel_notify.notify_waiters();
    }

    /// 瞬时性准入错误：放弃本次 occurrence 并将 cursor 推进至下一触发时刻，保持 schedule 活跃等待下次触发。
    pub(super) fn skip_admission(&self, scheduled: SystemTime) {
        let mut state = self.lock();
        if !state.admitting || state.next_system != Some(scheduled) {
            return;
        }
        advance_cursor(&mut state, scheduled);
        state.admitting = false;
    }

    /// `Foreign` 归属或本地命中 `seen` 时的游标推进：仅移动 cursor 而不写入 `seen`，避免非持有者将新持有者待补触发的 occurrence 误标为已执行。
    pub(super) fn advance_without_seen(&self, scheduled: SystemTime) -> bool {
        let mut state = self.lock();
        if !state.active || state.admitting || state.next_system != Some(scheduled) {
            return false;
        }
        advance_cursor(&mut state, scheduled);
        true
    }

    /// 供归属判定路径只读探测当前到期时刻、occurrence id 及本地 `seen` 命中状态，不占用 `admitting`。
    pub(super) fn peek_owned(&self) -> Option<(SystemTime, CronOccurrenceId, bool)> {
        let state = self.lock();
        if !state.active || state.admitting {
            return None;
        }
        let scheduled = state.next_system?;
        let millis = unix_ms(scheduled)?;
        let occurrence_id = CronOccurrenceId::new(self.id, millis);
        Some((
            scheduled,
            occurrence_id,
            state.seen.contains(&occurrence_id),
        ))
    }

    /// 落后多个触发点时将 cursor 合并至不晚于 `now` 的最后一个 occurrence，与 `CronMisfire::Latest` 一致。
    pub(super) fn merge_backlog(&self, now: Instant) -> bool {
        let mut state = self.lock();
        if !state.active || state.admitting {
            return false;
        }
        let Some((latest, due)) = latest_due(&state, now) else {
            return false;
        };
        state.next_system = Some(latest);
        state.next_due = Some(due);
        true
    }

    /// 显式取消：停用记录并置 `revoked`，作为 `dead_high_water` 与探针判定当前代次已取消的依据。
    pub(super) fn revoke(&self) -> bool {
        let cancelled = self.cancel();
        self.revoked.store(true, Ordering::Release);
        cancelled
    }

    pub fn is_revoked(&self) -> bool {
        self.revoked.load(Ordering::Acquire)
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

    /// 区分活跃 schedule 与已取消但因结果 TTL 尚未移除的占位记录。
    pub fn is_active(&self) -> bool {
        self.lock().active
    }

    pub fn incarnation(&self) -> u64 {
        self.incarnation.load(Ordering::Acquire)
    }

    /// 采纳集群中更高的代次并将本地触发窗口与版本号清零，保证后续交接与去重按新代次计算。
    pub fn adopt_incarnation(&self, incarnation: u64) -> bool {
        let mut state = self.lock();
        // 代次严格单调递增，防止并发探测与重宣告将进度回退至低代次。
        if !state.active || state.admitting || incarnation <= self.incarnation() {
            return false;
        }
        self.incarnation.store(incarnation, Ordering::Release);
        state.seen.clear();
        state.revision = 0;
        state.applied_revision = 0;
        let next = initial_occurrence(&state.schedule);
        if let Some((next_system, next_due)) = next {
            state.next_system = Some(next_system);
            state.next_due = Some(next_due);
            state.retry_after = None;
        }
        true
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

    fn lock(&self) -> Tracked<'_, super::CronRecordState> {
        Tracked::new(
            self.state.lock().unwrap_or_else(|error| error.into_inner()),
            &self.epoch,
        )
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
