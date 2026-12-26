//! 时间与分桶工具：复用 `kxed-duration` 的时长编解码，提供 UTC 日边界、秒级分桶、IANA 业务日、HTTP-date 与 RFC 3339 互转。

mod business_day;
mod http_date;

pub use business_day::BusinessDay;
pub use http_date::{format_http_date, format_http_date_unix_secs, parse_http_date};
pub use kxed_duration::{
    Error as DurationParseError, format_duration, format_timestamp, parse_duration,
};

use jiff::Timestamp;
use jiff::civil::{Date, DateTime};
use std::fmt;
use std::time::{Duration, SystemTime, UNIX_EPOCH};

/// 单个 UTC 自然日的秒数。
pub const SECONDS_PER_DAY: i64 = 86_400;

/// 校验并规范化 IANA 时区名称（如 `"Asia/Dubai"`、`"UTC"`）；无效或含空白外非法文本返回 [`TimeError::InvalidTimeZone`]。
pub fn normalize_iana_timezone(iana: &str) -> Result<String, TimeError> {
    let trimmed = iana.trim();
    if trimmed.is_empty() || trimmed.len() > 64 {
        return Err(TimeError::InvalidTimeZone(iana.to_owned()));
    }
    let tz = jiff::tz::TimeZone::get(trimmed)
        .map_err(|_| TimeError::InvalidTimeZone(trimmed.to_owned()))?;
    let canonical = tz
        .iana_name()
        .ok_or_else(|| TimeError::InvalidTimeZone(trimmed.to_owned()))?;
    Ok(canonical.to_owned())
}

/// 判断字符串是否为合法的 IANA 时区名称。
pub fn is_valid_iana_timezone(iana: &str) -> bool {
    normalize_iana_timezone(iana).is_ok()
}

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

/// 返回当前系统时钟对应的 Unix 微秒时间戳（`i64`），早于纪元时返回 `0`。
pub fn now_unix_micros_i64() -> i64 {
    SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .map_or(0, |elapsed| {
            i64::try_from(elapsed.as_micros()).unwrap_or(i64::MAX)
        })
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

/// 时间解析、时区或分桶参数错误。
#[derive(Clone, Debug, PartialEq, Eq)]
#[non_exhaustive]
pub enum TimeError {
    /// 输入文本不是受支持的 RFC 3339、HTTP-date 或 ISO 日期时间格式。
    InvalidTimestamp(String),
    /// 输入文本不是合法的 IANA 时区名称。
    InvalidTimeZone(String),
    /// 分桶步长或时长为零或超出支持范围。
    InvalidStep(String),
    /// 时刻超出 `SystemTime` 或目标整数精度可表示范围。
    OutOfRange(String),
}

impl fmt::Display for TimeError {
    fn fmt(&self, formatter: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            Self::InvalidTimestamp(text) => write!(formatter, "invalid timestamp: {text}"),
            Self::InvalidTimeZone(tz) => write!(formatter, "invalid IANA time zone: {tz}"),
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

/// 将 Unix 秒向下对齐到整秒 `bucket` 的整数倍刻度；步长为零、含亚秒小数或溢出时返回 `None`。
pub fn floor_bucket_secs(unix_secs: i64, bucket: Duration) -> Option<i64> {
    if bucket.subsec_nanos() != 0 {
        return None;
    }
    let step = i64::try_from(bucket.as_secs()).ok()?;
    if step <= 0 {
        return None;
    }
    unix_secs.div_euclid(step).checked_mul(step)
}

/// 将 Unix 毫秒向下对齐到整毫秒 `bucket` 的整数倍刻度；步长为零、含亚毫秒小数或溢出时返回 `None`。
pub fn floor_bucket_ms(unix_ms: i64, bucket: Duration) -> Option<i64> {
    if bucket.subsec_nanos() % 1_000_000 != 0 {
        return None;
    }
    let step = i64::try_from(bucket.as_millis()).ok()?;
    if step <= 0 {
        return None;
    }
    unix_ms.div_euclid(step).checked_mul(step)
}

/// 将 Unix 纳秒向下对齐到 `bucket` 的整数倍刻度，完整保留 `Duration` 亚秒精度；步长为零或溢出时返回 `None`。
pub fn floor_bucket_nanos(unix_nanos: i128, bucket: Duration) -> Option<i128> {
    let step = i128::try_from(bucket.as_nanos()).ok()?;
    if step <= 0 {
        return None;
    }
    unix_nanos.div_euclid(step).checked_mul(step)
}

/// 将 `SystemTime` 向零截断到微秒精度（与数据库 `DATETIME(6)` 精度一致）。
pub fn truncate_micros(time: SystemTime) -> SystemTime {
    match time.duration_since(UNIX_EPOCH) {
        Ok(elapsed) => {
            let truncated = Duration::new(elapsed.as_secs(), elapsed.subsec_micros() * 1_000);
            UNIX_EPOCH + truncated
        }
        Err(before) => {
            let delta = before.duration();
            let subsec_nanos = delta.subsec_nanos();
            let rem = subsec_nanos % 1_000;
            if rem == 0 {
                time
            } else {
                // 负时间戳向下取整到微秒边界，避免截断后反超原时刻。
                let rounded = Duration::new(delta.as_secs(), subsec_nanos - rem + 1_000);
                UNIX_EPOCH.checked_sub(rounded).unwrap_or(time)
            }
        }
    }
}

/// 将 `SystemTime` 换算为有符号 Unix 秒（支持纪元前负时间戳，向下取整）。
pub fn system_time_to_unix_secs(time: SystemTime) -> Result<i64, TimeError> {
    let nanos = system_time_to_unix_nanos(time)?;
    i64::try_from(nanos.div_euclid(1_000_000_000))
        .map_err(|_| TimeError::OutOfRange("unix seconds overflow i64".to_owned()))
}

/// 将 `SystemTime` 换算为有符号 Unix 微秒（支持纪元前负时间戳，向下取整）。
pub fn system_time_to_unix_micros(time: SystemTime) -> Result<i64, TimeError> {
    let nanos = system_time_to_unix_nanos(time)?;
    i64::try_from(nanos.div_euclid(1_000))
        .map_err(|_| TimeError::OutOfRange("unix microseconds overflow i64".to_owned()))
}

/// 由有符号 Unix 秒构造 `SystemTime`。
pub fn system_time_from_unix_secs(unix_secs: i64) -> Result<SystemTime, TimeError> {
    let total_nanos = i128::from(unix_secs) * 1_000_000_000;
    unix_nanos_to_system_time(total_nanos)
        .ok_or_else(|| TimeError::OutOfRange(format!("unix_secs={unix_secs}")))
}

/// 由有符号 Unix 微秒构造 `SystemTime`。
pub fn system_time_from_unix_micros(unix_micros: i64) -> Result<SystemTime, TimeError> {
    let total_nanos = i128::from(unix_micros) * 1_000;
    unix_nanos_to_system_time(total_nanos)
        .ok_or_else(|| TimeError::OutOfRange(format!("unix_micros={unix_micros}")))
}

/// 严格解析带时区偏移或 `Z` 的 RFC 3339 时刻。
pub fn parse_rfc3339(input: &str) -> Result<SystemTime, TimeError> {
    let trimmed = input.trim();
    if trimmed.is_empty() {
        return Err(TimeError::InvalidTimestamp("empty input".to_owned()));
    }
    let ts = trimmed
        .parse::<Timestamp>()
        .map_err(|_| TimeError::InvalidTimestamp(trimmed.to_owned()))?;
    timestamp_to_system_time(ts)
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

/// 将 `SystemTime` 格式化为 UTC RFC 3339（截断至微秒精度，整秒省略小数，非零微秒去尾零，`Z` 结尾）。
pub fn format_rfc3339_utc(time: SystemTime) -> Result<String, TimeError> {
    let micros_total = system_time_to_unix_micros(time)?;
    let ts = Timestamp::from_microsecond(micros_total)
        .map_err(|error| TimeError::OutOfRange(error.to_string()))?;
    let dt = jiff::tz::Offset::UTC.to_datetime(ts);
    let micros = dt.subsec_nanosecond() / 1_000;
    if micros == 0 {
        Ok(format!(
            "{:04}-{:02}-{:02}T{:02}:{:02}:{:02}Z",
            dt.year(),
            dt.month(),
            dt.day(),
            dt.hour(),
            dt.minute(),
            dt.second(),
        ))
    } else {
        let frac = format!("{micros:06}");
        let trimmed = frac.trim_end_matches('0');
        Ok(format!(
            "{:04}-{:02}-{:02}T{:02}:{:02}:{:02}.{trimmed}Z",
            dt.year(),
            dt.month(),
            dt.day(),
            dt.hour(),
            dt.minute(),
            dt.second(),
        ))
    }
}

/// 将 Unix 秒格式化为整秒 UTC RFC 3339（`YYYY-MM-DDTHH:MM:SSZ`）。
pub fn format_rfc3339_utc_secs(unix_secs: i64) -> Result<String, TimeError> {
    let ts = Timestamp::from_second(unix_secs)
        .map_err(|error| TimeError::OutOfRange(error.to_string()))?;
    let dt = jiff::tz::Offset::UTC.to_datetime(ts);
    Ok(format!(
        "{:04}-{:02}-{:02}T{:02}:{:02}:{:02}Z",
        dt.year(),
        dt.month(),
        dt.day(),
        dt.hour(),
        dt.minute(),
        dt.second(),
    ))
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

fn system_time_to_unix_nanos(time: SystemTime) -> Result<i128, TimeError> {
    match time.duration_since(UNIX_EPOCH) {
        Ok(elapsed) => i128::try_from(elapsed.as_nanos())
            .map_err(|_| TimeError::OutOfRange("timestamp exceeds i128 nanos".to_owned())),
        Err(before) => {
            let delta = i128::try_from(before.duration().as_nanos())
                .map_err(|_| TimeError::OutOfRange("timestamp exceeds i128 nanos".to_owned()))?;
            delta
                .checked_neg()
                .ok_or_else(|| TimeError::OutOfRange("timestamp exceeds i128 nanos".to_owned()))
        }
    }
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

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn iana_timezone_validation_and_normalization_work_for_common_zones() {
        assert_eq!(normalize_iana_timezone("Asia/Dubai").unwrap(), "Asia/Dubai");
        assert_eq!(normalize_iana_timezone("  UTC  ").unwrap(), "UTC");
        assert_eq!(
            normalize_iana_timezone("America/New_York").unwrap(),
            "America/New_York"
        );
        assert!(is_valid_iana_timezone("Asia/Kolkata"));
        assert!(!is_valid_iana_timezone(""));
        assert!(!is_valid_iana_timezone("   "));
        assert!(!is_valid_iana_timezone("Mars/Phobos"));
    }
}
