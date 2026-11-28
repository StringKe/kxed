//! 每小时、每天、每周固定时刻的计划，与手写的六段表达式是同一个计划，按 UTC 解释；要按时区触发时用 `parse` 写 `CRON_TZ=` 前缀。

use super::CronSchedule;
use crate::task::TriggerError;

/// ISO 8601 的星期编号：1 是周一，7 是周日。
const WEEKDAYS: [&str; 7] = ["MON", "TUE", "WED", "THU", "FRI", "SAT", "SUN"];

impl CronSchedule {
    /// 每小时第 `minute`（0 到 59）分的第 0 秒，等同 `parse("0 {minute} * * * *")`。
    pub fn hourly_at(minute: u8) -> Result<Self, TriggerError> {
        let minute = within("minute", minute, 59)?;
        Self::parse(format!("0 {minute} * * * *"))
    }

    /// 每天 `hour`（0 到 23）点 `minute` 分，等同 `parse("0 {minute} {hour} * * *")`。
    pub fn daily_at(hour: u8, minute: u8) -> Result<Self, TriggerError> {
        let (hour, minute) = (within("hour", hour, 23)?, within("minute", minute, 59)?);
        Self::parse(format!("0 {minute} {hour} * * *"))
    }

    /// 每周 `weekday` 的 `hour` 点 `minute` 分，星期按 ISO 8601 编号（1 是周一，7 是周日），等同 `parse("0 {minute} {hour} * * MON")`。
    pub fn weekly_at(weekday: u8, hour: u8, minute: u8) -> Result<Self, TriggerError> {
        let day = WEEKDAYS
            .get(usize::from(weekday).wrapping_sub(1))
            .ok_or_else(|| out_of_range("weekday", weekday, "1..=7, 1 is Monday"))?;
        let (hour, minute) = (within("hour", hour, 23)?, within("minute", minute, 59)?);
        Self::parse(format!("0 {minute} {hour} * * {day}"))
    }
}

fn within(field: &str, value: u8, max: u8) -> Result<u8, TriggerError> {
    if value <= max {
        return Ok(value);
    }
    Err(out_of_range(field, value, &format!("0..={max}")))
}

fn out_of_range(field: &str, value: u8, range: &str) -> TriggerError {
    TriggerError::CronSyntax(format!("{field} must be in {range}; got {value}"))
}
