use super::{CronPending, CronRecord, HandoffIntent, OccurrenceRef, SeenHandoffReply, SEEN_LIMIT};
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
        advance_cursor(&mut state, pending.scheduled);
        state.admitting = false;
        state.revision += 1;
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
        advance_cursor(&mut state, scheduled);
        state.admitting = false;
    }

    /// owner 判定为 `Foreign`，或本进程本地命中 `seen` 时的推进：只移动 cursor，
    /// **不写 seen**。owner 换代窗口内所有非 owner 都会对同一个 occurrence 调用
    /// 它；若写 seen 会把该 occurrence 永久钉死为「已跑过」，新 owner 也补不上。
    pub(super) fn advance_without_seen(&self, scheduled: SystemTime) -> bool {
        let mut state = self.lock();
        if !state.active || state.admitting || state.next_system != Some(scheduled) {
            return false;
        }
        advance_cursor(&mut state, scheduled);
        true
    }

    /// 供 owner 判定路径只读探测：不消耗 `admitting`，只报告「如果现在要处理，
    /// 这条 schedule 的 scheduled instant、occurrence id 与是否已经 `seen`」。
    pub(super) fn peek_owned(&self) -> Option<(SystemTime, CronOccurrenceId, bool)> {
        let state = self.lock();
        if !state.active || state.admitting {
            return None;
        }
        let scheduled = state.next_system?;
        let millis = unix_millis(scheduled)?;
        let occurrence_id = CronOccurrenceId::new(self.id, millis);
        Some((
            scheduled,
            occurrence_id,
            state.seen.contains(&occurrence_id),
        ))
    }

    /// owner 侧落后超过 `limit` 个 instant 时直接跳到 `next_after(now)`，不再
    /// 逐个补跑；返回跳过数，`None` 表示未超限。`now` 借 `next_system`/
    /// `next_due` 换算成 `SystemTime`，不直接读可能被测试暂停的时钟。
    pub(super) fn catch_up_skip(&self, limit: usize, now: Instant) -> Option<usize> {
        let mut state = self.lock();
        if !state.active || state.admitting {
            return None;
        }
        let next_system = state.next_system?;
        let next_due = state.next_due?;
        if next_due > now {
            return None;
        }
        let elapsed = now.checked_duration_since(next_due).unwrap_or_default();
        let now_as_system_time = next_system.checked_add(elapsed)?;
        let backlog = backlog_count(&state.schedule, next_system, now_as_system_time, limit);
        if backlog <= limit {
            return None;
        }
        let jumped_system = next_after(&state.schedule, now_as_system_time)?;
        let delay = jumped_system.duration_since(now_as_system_time).ok()?;
        let jumped_due = now.checked_add(delay)?;
        state.next_system = Some(jumped_system);
        state.next_due = Some(jumped_due);
        Some(backlog)
    }

    /// `Owned -> Foreign` 翻转时构造发给新 owner 的 handoff 快照；schedule 已经
    /// 被取消（`next_system` 为空）时没有可交接的内容。
    pub(super) fn handoff_snapshot(&self) -> Option<HandoffIntent> {
        let state = self.lock();
        let cursor = state.next_system?;
        let cursor_unix_millis = unix_millis(cursor)?;
        Some(HandoffIntent {
            schedule_id: self.id,
            revision: state.revision,
            cursor_unix_millis,
            seen: state.seen.iter().copied().collect(),
        })
    }

    /// 接收侧合并 handoff 快照：`revision` 不高于本地已应用版本视为 late 或重复交接，回 `Stale` 且不改状态；
    /// 否则合并 seen（保留最新 8 条）、cursor 只前进、记录新的 `applied_revision`。
    /// record 已被取消（不再 `active`）时没有状态可以接手，统一回 `Unknown`。
    pub fn apply_seen_handoff(
        &self,
        revision: u64,
        cursor_unix_millis: i64,
        seen: &[CronOccurrenceId],
    ) -> SeenHandoffReply {
        let mut state = self.lock();
        if !state.active {
            return SeenHandoffReply::Unknown;
        }
        if revision <= state.applied_revision {
            return SeenHandoffReply::Stale;
        }
        state.applied_revision = revision;
        for id in seen {
            if !state.seen.contains(id) {
                state.seen.push_back(*id);
            }
        }
        while state.seen.len() > SEEN_LIMIT {
            state.seen.pop_front();
        }
        // 本地正在 admit 的 occurrence 以 `next_system == scheduled` 为 commit 前提，
        // 此时移动 cursor 会让该次 commit 静默失败；seen 与 revision 照常合并，cursor 等下一轮。
        if let Some(cursor) =
            system_time_from_millis(cursor_unix_millis).filter(|_| !state.admitting)
        {
            if state.next_system.is_none_or(|local| cursor > local) {
                let due = match cursor.duration_since(SystemTime::now()) {
                    Ok(delay) => Instant::now().checked_add(delay),
                    Err(_) => Some(Instant::now()),
                };
                state.next_system = Some(cursor);
                state.next_due = due;
            }
        }
        SeenHandoffReply::Applied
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

    /// `schedule_cron` 幂等命中时用它区分「复用既有 schedule」与「已 cancel、
    /// 仅为 result TTL 保留、需要先移除再新建」这两条 lookup 命中分支。
    pub fn is_active(&self) -> bool {
        self.lock().active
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

/// `commit` / `skip_admission` / `advance_without_seen` 共用的 cursor 前进算法：
/// 从 `scheduled` 推算下一个 instant，`next_due` 沿用与 `scheduled` 相同的相对延迟。
fn advance_cursor(state: &mut super::CronRecordState, scheduled: SystemTime) {
    let next = next_after(&state.schedule, scheduled);
    state.next_due = next.and_then(|next| {
        let delay = next.duration_since(scheduled).ok()?;
        state.next_due?.checked_add(delay)
    });
    state.next_system = next;
}

fn next_after(schedule: &cron::Schedule, after: SystemTime) -> Option<SystemTime> {
    let after: DateTime<Utc> = after.into();
    schedule.after(&after).next().map(Into::into)
}

/// 从 `next_system`（含）到 `now` 之间被跳过的 occurrence 数，最多数到
/// `limit + 1` 就提前退出，避免高频 schedule 长时间暂停后把这次判断本身
/// 变成一次无界扫描。
fn backlog_count(
    schedule: &cron::Schedule,
    next_system: SystemTime,
    now: SystemTime,
    limit: usize,
) -> usize {
    if next_system > now {
        return 0;
    }
    let after: DateTime<Utc> = next_system.into();
    1 + schedule
        .after(&after)
        .take(limit)
        .take_while(|occurrence| SystemTime::from(*occurrence) <= now)
        .count()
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

/// `unix_millis` 的反函数，供 `apply_seen_handoff` 把 wire 上的 cursor 还原
/// 成本地可比较的 `SystemTime`；负数（理论上不该出现）视为不可用。
fn system_time_from_millis(millis: i64) -> Option<SystemTime> {
    let millis = u64::try_from(millis).ok()?;
    UNIX_EPOCH.checked_add(std::time::Duration::from_millis(millis))
}
