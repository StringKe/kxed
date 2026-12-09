//! 时间与分桶工具：复用 `kxed-duration` 的时长编解码，提供 UTC 日边界、秒级时间分桶与宽松时间解析。

pub use kxed_duration::{
    format_duration, format_timestamp, parse_duration, Error as DurationParseError,
};

use jiff::civil::{Date, DateTime};
use jiff::Timestamp;
use std::fmt;
use std::time::{Duration, SystemTime, UNIX_EPOCH};

/// 单个 UTC 自然日的秒数。
pub const SECONDS_PER_DAY: i64 = 86_400;

/// 将时长换算为毫秒（`i64`），溢出时饱和到 `i64::MAX`。
pub fn duration_ms_i64(duration: Duration) -> i64 {
    i64::try_from(duration.as_millis()).unwrap_or(i64::MAX)
}

/// 返回当前系统时钟对应的 Unix 毫秒时间戳（`i64`），早于纪元时返回 `0`。
pub fn now_unix_ms_i64() -> i64 {
    SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .map_or(0, duration_ms_i64)
}

/// 返回当前系统时钟对应的 Unix 毫秒时间戳（`u64`），早于纪元时返回 `0`。
pub fn now_unix_ms_u64() -> u64 {
    SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .map_or(0, |elapsed| {
            u64::try_from(elapsed.as_millis()).unwrap_or(u64::MAX)
        })
}

/// 返回当前系统时钟对应的 Unix 秒时间戳（`u64`），早于纪元时返回 `0`。
pub fn now_unix_secs_u64() -> u64 {
    SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .map_or(0, |elapsed| elapsed.as_secs())
}

/// 时间解析或分桶参数错误。
#[derive(Clone, Debug, PartialEq, Eq)]
#[non_exhaustive]
pub enum TimeError {
    /// 输入文本不是受支持的 RFC 3339 或 ISO 日期时间格式。
    InvalidTimestamp(String),
    /// 分桶步长或时长为零或超出支持范围。
    InvalidStep(String),
    /// 时刻超出 `SystemTime` 可表示范围。
    OutOfRange(String),
}

impl fmt::Display for TimeError {
    fn fmt(&self, formatter: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            Self::InvalidTimestamp(text) => write!(formatter, "invalid timestamp: {text}"),
            Self::InvalidStep(reason) => write!(formatter, "invalid time step: {reason}"),
            Self::OutOfRange(reason) => write!(formatter, "timestamp out of range: {reason}"),
        }
    }
}

impl std::error::Error for TimeError {}

/// 返回给定 Unix 秒所属 UTC 自然日的 00:00:00 秒数（支持纪元前负时间戳）。
pub const fn start_of_utc_day_secs(unix_secs: i64) -> i64 {
    unix_secs.div_euclid(SECONDS_PER_DAY) * SECONDS_PER_DAY
}

/// 将 Unix 秒向下对齐到 `bucket` 整数倍刻度；步长小于 1 秒或溢出时返回 `None`。
pub fn floor_bucket_secs(unix_secs: i64, bucket: Duration) -> Option<i64> {
    let step = i64::try_from(bucket.as_secs()).ok()?;
    if step <= 0 {
        return None;
    }
    unix_secs.div_euclid(step).checked_mul(step)
}

/// 宽松解析 RFC 3339 时刻、无时区空格分隔 ISO 时间（按 UTC）或纯日期 `YYYY-MM-DD`（按 UTC 零点）。
pub fn parse_rfc3339_lenient(input: &str) -> Result<SystemTime, TimeError> {
    let trimmed = input.trim();
    if trimmed.is_empty() {
        return Err(TimeError::InvalidTimestamp("empty input".to_owned()));
    }
    if let Ok(ts) = trimmed.parse::<Timestamp>() {
        return timestamp_to_system_time(ts);
    }
    let normalized = normalize_lenient_timestamp(trimmed);
    if let Ok(ts) = normalized.parse::<Timestamp>() {
        return timestamp_to_system_time(ts);
    }
    if let Ok(dt) = normalized.parse::<DateTime>() {
        let ts = jiff::tz::Offset::UTC
            .to_timestamp(dt)
            .map_err(|error| TimeError::InvalidTimestamp(error.to_string()))?;
        return timestamp_to_system_time(ts);
    }
    if let Ok(date) = trimmed.parse::<Date>() {
        let ts = jiff::tz::Offset::UTC
            .to_timestamp(date.at(0, 0, 0, 0))
            .map_err(|error| TimeError::InvalidTimestamp(error.to_string()))?;
        return timestamp_to_system_time(ts);
    }
    Err(TimeError::InvalidTimestamp(trimmed.to_owned()))
}

fn normalize_lenient_timestamp(input: &str) -> String {
    let mut output = String::with_capacity(input.len());
    for (index, character) in input.char_indices() {
        if index == 10 && (character == ' ' || character == 't') {
            output.push('T');
        } else if character == 'z' {
            output.push('Z');
        } else {
            output.push(character);
        }
    }
    output
}

fn timestamp_to_system_time(ts: Timestamp) -> Result<SystemTime, TimeError> {
    let secs = ts.as_second();
    let subsec_nanos = ts.subsec_nanosecond();
    let total_nanos = i128::from(secs) * 1_000_000_000 + i128::from(subsec_nanos);
    unix_nanos_to_system_time(total_nanos).ok_or_else(|| TimeError::OutOfRange(ts.to_string()))
}

fn unix_nanos_to_system_time(total_nanos: i128) -> Option<SystemTime> {
    if total_nanos >= 0 {
        let secs = u64::try_from(total_nanos / 1_000_000_000).ok()?;
        let nanos = u32::try_from(total_nanos % 1_000_000_000).ok()?;
        UNIX_EPOCH.checked_add(Duration::new(secs, nanos))
    } else {
        let abs = total_nanos.unsigned_abs();
        let secs = u64::try_from(abs / 1_000_000_000).ok()?;
        let nanos = u32::try_from(abs % 1_000_000_000).ok()?;
        UNIX_EPOCH.checked_sub(Duration::new(secs, nanos))
    }
}
