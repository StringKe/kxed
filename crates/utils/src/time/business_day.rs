//! IANA 业务日切分：统一替代各应用手写的固定秒偏移或 UTC 字符串截断切日，正确处理半小时时区与夏令时。

use super::TimeError;
use jiff::civil::Date;
use jiff::tz::{AmbiguousOffset, TimeZone};
use jiff::Timestamp;

/// IANA 时区驱动的业务日边界计算器。
#[derive(Clone, Debug)]
pub struct BusinessDay {
    tz: TimeZone,
}

impl BusinessDay {
    /// 按 IANA 时区名（如 `"Asia/Dubai"`、`"Asia/Kolkata"`、`"America/New_York"`）构造业务日计算器。
    pub fn parse(iana: &str) -> Result<Self, TimeError> {
        let trimmed = iana.trim();
        if trimmed.is_empty() {
            return Err(TimeError::InvalidTimeZone(iana.to_owned()));
        }
        let tz = TimeZone::get(trimmed)
            .map_err(|_| TimeError::InvalidTimeZone(trimmed.to_owned()))?;
        Ok(Self { tz })
    }

    /// 构造 UTC 业务日计算器。
    pub fn utc() -> Self {
        Self { tz: TimeZone::UTC }
    }

    /// 返回当前业务日绑定的 IANA 时区名称（UTC 返回 `Some("UTC")`）。
    pub fn iana_name(&self) -> Option<&str> {
        self.tz.iana_name()
    }

    /// 返回给定 Unix 秒在该业务时区下的 `YYYY-MM-DD` 日期串。
    pub fn date_string(&self, unix_secs: i64) -> Result<String, TimeError> {
        let ts = timestamp_from_secs(unix_secs)?;
        Ok(self.tz.to_datetime(ts).date().to_string())
    }

    /// 返回给定 Unix 秒在该业务时区下的 `YYYYMMDD` 紧凑日期码。
    pub fn compact_date_code(&self, unix_secs: i64) -> Result<String, TimeError> {
        let ts = timestamp_from_secs(unix_secs)?;
        let date = self.tz.to_datetime(ts).date();
        Ok(format!(
            "{:04}{:02}{:02}",
            date.year(),
            date.month(),
            date.day()
        ))
    }

    /// 返回给定 Unix 秒所在业务日的半开起止区间 `[start_unix, next_day_start_unix)`，兼容夏令时 23h/25h 与子夜跳变。
    pub fn day_bounds_unix(&self, unix_secs: i64) -> Result<(i64, i64), TimeError> {
        let ts = timestamp_from_secs(unix_secs)?;
        let date = self.tz.to_datetime(ts).date();
        self.bounds_for_date(date)
    }

    /// 判断两个 Unix 秒是否落在该业务时区的同一自然日。
    pub fn is_same_day(&self, left_unix: i64, right_unix: i64) -> Result<bool, TimeError> {
        let left = timestamp_from_secs(left_unix)?;
        let right = timestamp_from_secs(right_unix)?;
        Ok(self.tz.to_datetime(left).date() == self.tz.to_datetime(right).date())
    }

    /// 解析 `YYYY-MM-DD` 业务日期并返回该业务日的半开起止区间 `[start_unix, next_day_start_unix)`。
    pub fn date_bounds_unix(&self, date: &str) -> Result<(i64, i64), TimeError> {
        let parsed = parse_civil_date(date)?;
        self.bounds_for_date(parsed)
    }

    /// 解析 `YYYY-MM-DD` 业务日期并返回次日零点 Unix 秒（即该业务日半开区间上界）。
    pub fn end_of_date_unix(&self, date: &str) -> Result<i64, TimeError> {
        let (_, end) = self.date_bounds_unix(date)?;
        Ok(end)
    }

    fn bounds_for_date(&self, date: Date) -> Result<(i64, i64), TimeError> {
        let start = start_of_day_unix(&self.tz, date)?;
        let next = date
            .tomorrow()
            .map_err(|error| TimeError::OutOfRange(error.to_string()))?;
        let end = start_of_day_unix(&self.tz, next)?;
        Ok((start, end))
    }
}

/// 计算自然日 `date` 在 `tz` 下的首个真实 UTC Unix 秒：秋回重复取早、春跳跨越子夜取跃迁瞬间。
fn start_of_day_unix(tz: &TimeZone, date: Date) -> Result<i64, TimeError> {
    let midnight = date.at(0, 0, 0, 0);
    let ambiguous = tz.to_ambiguous_zoned_datetime(midnight);
    match ambiguous.offset() {
        AmbiguousOffset::Unambiguous { .. } | AmbiguousOffset::Fold { .. } => ambiguous
            .earlier()
            .map(|zdt| zdt.timestamp().as_second())
            .map_err(|error| TimeError::OutOfRange(error.to_string())),
        AmbiguousOffset::Gap { before, .. } => {
            let before_ts = before
                .to_timestamp(midnight)
                .map_err(|error| TimeError::OutOfRange(error.to_string()))?;
            if let Some(transition) = tz.preceding(before_ts).next() {
                if tz.to_datetime(transition.timestamp()).date() == date {
                    return Ok(transition.timestamp().as_second());
                }
            }
            if let Some(transition) = tz.following(before_ts).next() {
                if tz.to_datetime(transition.timestamp()).date() == date {
                    return Ok(transition.timestamp().as_second());
                }
            }
            ambiguous
                .compatible()
                .map(|zdt| zdt.timestamp().as_second())
                .map_err(|error| TimeError::OutOfRange(error.to_string()))
        }
    }
}

fn timestamp_from_secs(unix_secs: i64) -> Result<Timestamp, TimeError> {
    Timestamp::from_second(unix_secs).map_err(|error| TimeError::OutOfRange(error.to_string()))
}

fn parse_civil_date(input: &str) -> Result<Date, TimeError> {
    let trimmed = input.trim();
    trimmed
        .parse::<Date>()
        .map_err(|_| TimeError::InvalidTimestamp(trimmed.to_owned()))
}
