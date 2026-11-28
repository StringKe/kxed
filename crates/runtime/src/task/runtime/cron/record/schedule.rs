use crate::task::trigger::CompiledCron;
use jiff::Timestamp;
use std::time::{SystemTime, UNIX_EPOCH};
use tokio::time::Instant;

/// `commit` / `skip_admission` / `advance_without_seen` 共用的 cursor 前进算法：从 `scheduled` 推算下一个 instant，`next_due` 沿用与 `scheduled` 相同的相对延迟。
pub(super) fn advance_cursor(state: &mut super::super::CronRecordState, scheduled: SystemTime) {
    state.retry_after = None;
    let next = next_after(&state.schedule, scheduled);
    state.next_due = next.and_then(|next| {
        let delay = next.duration_since(scheduled).ok()?;
        state.next_due?.checked_add(delay)
    });
    state.next_system = next;
}

fn next_after(schedule: &CompiledCron, after: SystemTime) -> Option<SystemTime> {
    schedule.next_after(after)
}

/// 不晚于 `now` 的最后一个 occurrence 及其 due instant，cursor 没有落后超过一个时为 `None`。
/// `now` 借 cursor 换算成 `SystemTime`，不直接读可能被测试暂停的时钟。
pub(super) fn latest_due(
    state: &super::super::CronRecordState,
    now: Instant,
) -> Option<(SystemTime, Instant)> {
    let next_system = state.next_system?;
    let next_due = state.next_due?;
    let now_system = next_system.checked_add(now.checked_duration_since(next_due)?)?;
    let latest = state.schedule.latest_until(
        Timestamp::try_from(next_system).ok()?,
        Timestamp::try_from(now_system).ok()?,
    );
    let latest = SystemTime::try_from(latest).ok()?;
    let gap = latest
        .duration_since(next_system)
        .ok()
        .filter(|gap| !gap.is_zero())?;
    Some((latest, next_due.checked_add(gap)?))
}

pub(crate) fn initial_occurrence(schedule: &CompiledCron) -> Option<(SystemTime, Instant)> {
    let now = SystemTime::now();
    let next = next_after(schedule, now)?;
    let delay = next.duration_since(now).ok()?;
    Some((next, Instant::now().checked_add(delay)?))
}

pub(in crate::task::runtime::cron) fn unix_ms(time: SystemTime) -> Option<i64> {
    let millis = time.duration_since(UNIX_EPOCH).ok()?.as_millis();
    i64::try_from(millis).ok()
}

/// `unix_ms` 的反函数，供 `apply_seen_handoff` 把 wire 上的 cursor 还原成本地可比较的 `SystemTime`；负数（理论上不该出现）视为不可用。
pub(in crate::task::runtime::cron) fn system_time_from_millis(millis: i64) -> Option<SystemTime> {
    let millis = u64::try_from(millis).ok()?;
    UNIX_EPOCH.checked_add(std::time::Duration::from_millis(millis))
}
