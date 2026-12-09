//! 时间与分桶工具：复用 `kxed-duration` 的时长编解码，提供 UTC 日边界、时间分桶、刻度序列与客户端时钟纠偏。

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

/// 返回给定 Unix 秒所属 UTC 自然日的左闭右开区间 `[start, end)`。
pub const fn utc_day_range_secs(unix_secs: i64) -> (i64, i64) {
    let start = start_of_utc_day_secs(unix_secs);
    (start, start.saturating_add(SECONDS_PER_DAY))
}

/// 返回 `SystemTime` 所属 UTC 自然日的 00:00:00 时刻。
pub fn start_of_utc_day(at: SystemTime) -> SystemTime {
    let secs = system_time_to_unix_secs(at);
    unix_secs_to_system_time(start_of_utc_day_secs(secs))
}

/// 返回 `SystemTime` 所属 UTC 自然日的左闭右开区间 `[start, end)`。
pub fn utc_day_range(at: SystemTime) -> (SystemTime, SystemTime) {
    let start = start_of_utc_day(at);
    let end = start
        .checked_add(Duration::from_secs(SECONDS_PER_DAY as u64))
        .unwrap_or(start);
    (start, end)
}

/// 将 Unix 秒向下对齐到 `bucket` 整数倍刻度；步长小于 1 秒或溢出时返回 `None`。
pub fn floor_bucket_secs(unix_secs: i64, bucket: Duration) -> Option<i64> {
    let step = i64::try_from(bucket.as_secs()).ok()?;
    if step <= 0 {
        return None;
    }
    unix_secs.div_euclid(step).checked_mul(step)
}

/// 将 `SystemTime` 向下对齐到 `bucket` 整数倍刻度；步长为 0 时返回 `None`。
pub fn floor_bucket(ts: SystemTime, bucket: Duration) -> Option<SystemTime> {
    let step_nanos = bucket.as_nanos();
    if step_nanos == 0 {
        return None;
    }
    let step_i128 = i128::try_from(step_nanos).ok()?;
    let nanos = system_time_to_unix_nanos(ts);
    let floored = nanos.div_euclid(step_i128).checked_mul(step_i128)?;
    unix_nanos_to_system_time(floored)
}

/// 按固定时间步长迭代 `[start, end)` 区间内所有对齐刻度的序列迭代器。
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct BucketIter {
    current: SystemTime,
    end: SystemTime,
    step: Duration,
    finished: bool,
}

impl BucketIter {
    /// 从 `floor_bucket(start, step)` 开始迭代所有严格早于 `end` 的时间桶起点。
    pub fn new(start: SystemTime, end: SystemTime, step: Duration) -> Result<Self, TimeError> {
        if step.is_zero() {
            return Err(TimeError::InvalidStep(
                "bucket step must be greater than zero".to_owned(),
            ));
        }
        let aligned = floor_bucket(start, step)
            .ok_or_else(|| TimeError::OutOfRange("cannot align bucket start".to_owned()))?;
        let finished = aligned >= end;
        Ok(Self {
            current: aligned,
            end,
            step,
            finished,
        })
    }

    /// 按调用方给定的 `start` 直接步进，不做向下对齐。
    pub fn exact(start: SystemTime, end: SystemTime, step: Duration) -> Result<Self, TimeError> {
        if step.is_zero() {
            return Err(TimeError::InvalidStep(
                "bucket step must be greater than zero".to_owned(),
            ));
        }
        let finished = start >= end;
        Ok(Self {
            current: start,
            end,
            step,
            finished,
        })
    }
}

impl Iterator for BucketIter {
    type Item = SystemTime;

    fn next(&mut self) -> Option<Self::Item> {
        if self.finished || self.current >= self.end {
            self.finished = true;
            return None;
        }
        let item = self.current;
        match self.current.checked_add(self.step) {
            Some(next) if next > self.current => self.current = next,
            _ => self.finished = true,
        }
        Some(item)
    }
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

/// 将客户端上报时间钳制在 `[server_ts - max_past, server_ts + max_future]` 窗口内，防时钟漂移污染指标。
pub fn clamp_event_time(
    client_ts: SystemTime,
    server_ts: SystemTime,
    max_past: Duration,
    max_future: Duration,
) -> SystemTime {
    let earliest = server_ts.checked_sub(max_past).unwrap_or(UNIX_EPOCH);
    let latest = server_ts.checked_add(max_future).unwrap_or(server_ts);
    if client_ts < earliest {
        earliest
    } else if client_ts > latest {
        latest
    } else {
        client_ts
    }
}

/// 将客户端上报 Unix 秒钳制在 `[server_secs - max_past, server_secs + max_future]` 内。
pub fn clamp_event_time_secs(
    client_secs: i64,
    server_secs: i64,
    max_past: Duration,
    max_future: Duration,
) -> i64 {
    let past = i64::try_from(max_past.as_secs()).unwrap_or(i64::MAX);
    let future = i64::try_from(max_future.as_secs()).unwrap_or(i64::MAX);
    let earliest = server_secs.saturating_sub(past);
    let latest = server_secs.saturating_add(future);
    client_secs.clamp(earliest, latest)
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

fn system_time_to_unix_secs(at: SystemTime) -> i64 {
    match at.duration_since(UNIX_EPOCH) {
        Ok(duration) => i64::try_from(duration.as_secs()).unwrap_or(i64::MAX),
        Err(error) => {
            let duration = error.duration();
            let secs = i64::try_from(duration.as_secs()).unwrap_or(i64::MAX);
            if duration.subsec_nanos() > 0 {
                secs.saturating_neg().saturating_sub(1)
            } else {
                secs.saturating_neg()
            }
        }
    }
}

fn unix_secs_to_system_time(unix_secs: i64) -> SystemTime {
    if unix_secs >= 0 {
        UNIX_EPOCH + Duration::from_secs(unix_secs as u64)
    } else {
        UNIX_EPOCH - Duration::from_secs(unix_secs.unsigned_abs())
    }
}

fn system_time_to_unix_nanos(at: SystemTime) -> i128 {
    match at.duration_since(UNIX_EPOCH) {
        Ok(duration) => i128::try_from(duration.as_nanos()).unwrap_or(i128::MAX),
        Err(error) => {
            let nanos = i128::try_from(error.duration().as_nanos()).unwrap_or(i128::MAX);
            -nanos
        }
    }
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
