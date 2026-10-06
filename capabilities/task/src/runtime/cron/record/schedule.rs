use chrono::{DateTime, Utc};
use std::time::{SystemTime, UNIX_EPOCH};
use tokio::time::Instant;

/// `commit` / `skip_admission` / `advance_without_seen` 共用的 cursor 前进算法：
/// 从 `scheduled` 推算下一个 instant，`next_due` 沿用与 `scheduled` 相同的相对延迟。
pub(super) fn advance_cursor(state: &mut super::super::CronRecordState, scheduled: SystemTime) {
    state.retry_after = None;
    let next = next_after(&state.schedule, scheduled);
    state.next_due = next.and_then(|next| {
        let delay = next.duration_since(scheduled).ok()?;
        state.next_due?.checked_add(delay)
    });
    state.next_system = next;
}

pub(super) fn next_after(schedule: &cron::Schedule, after: SystemTime) -> Option<SystemTime> {
    let after: DateTime<Utc> = after.into();
    schedule.after(&after).next().map(Into::into)
}

/// 从 `next_system`（含）到 `now` 之间被跳过的 occurrence 数，最多数到
/// `limit + 1` 就提前退出，避免高频 schedule 长时间暂停后把这次判断本身
/// 变成一次无界扫描。
pub(super) fn backlog_count(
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

pub(in crate::runtime::cron) fn unix_millis(time: SystemTime) -> Option<i64> {
    let millis = time.duration_since(UNIX_EPOCH).ok()?.as_millis();
    i64::try_from(millis).ok()
}

/// `unix_millis` 的反函数，供 `apply_seen_handoff` 把 wire 上的 cursor 还原
/// 成本地可比较的 `SystemTime`；负数（理论上不该出现）视为不可用。
pub(in crate::runtime::cron) fn system_time_from_millis(millis: i64) -> Option<SystemTime> {
    let millis = u64::try_from(millis).ok()?;
    UNIX_EPOCH.checked_add(std::time::Duration::from_millis(millis))
}
