//! `DateTimeUtc` 与 Unix 秒/微秒、`SystemTime` 及 RFC 3339 的微秒精度互转辅助，底层复用 `kxed_utils::time`。

use super::DateTimeUtc;
use kxed_utils::time::{
    format_rfc3339_utc as format_system_time_rfc3339_utc,
    parse_rfc3339 as parse_system_time_rfc3339,
    parse_rfc3339_lenient as parse_system_time_rfc3339_lenient, system_time_from_unix_micros,
    system_time_to_unix_micros, TimeError,
};
use std::time::SystemTime;

/// 将 `DateTimeUtc` 向下截断到微秒精度（与 `DATETIME(6)` 落库精度一致，支持纪元前负时间戳）。
pub fn truncate_micros(dt: DateTimeUtc) -> DateTimeUtc {
    let nanos = dt.unix_timestamp_nanos();
    let floored = nanos - nanos.rem_euclid(1_000);
    DateTimeUtc::from_unix_timestamp_nanos(floored).unwrap_or(dt)
}

/// 由有符号 Unix 秒构造 `DateTimeUtc`。
pub fn from_unix_secs(secs: i64) -> Result<DateTimeUtc, TimeError> {
    let nanos = i128::from(secs) * 1_000_000_000;
    DateTimeUtc::from_unix_timestamp_nanos(nanos)
        .map_err(|error| TimeError::OutOfRange(error.to_string()))
}

/// 由有符号 Unix 微秒构造 `DateTimeUtc`。
pub fn from_unix_micros(micros: i64) -> Result<DateTimeUtc, TimeError> {
    let nanos = i128::from(micros) * 1_000;
    DateTimeUtc::from_unix_timestamp_nanos(nanos)
        .map_err(|error| TimeError::OutOfRange(error.to_string()))
}

/// 提取 `DateTimeUtc` 对应的有符号 Unix 秒（向下取整）。
pub fn to_unix_secs(dt: DateTimeUtc) -> i64 {
    dt.unix_timestamp()
}

/// 提取 `DateTimeUtc` 对应的有符号 Unix 微秒（向下取整）。
pub fn to_unix_micros(dt: DateTimeUtc) -> Result<i64, TimeError> {
    i64::try_from(dt.unix_timestamp_nanos().div_euclid(1_000))
        .map_err(|_| TimeError::OutOfRange("unix microseconds overflow i64".to_owned()))
}

/// 由 `SystemTime` 转为微秒精度 `DateTimeUtc`。
pub fn from_system_time(time: SystemTime) -> Result<DateTimeUtc, TimeError> {
    let micros = system_time_to_unix_micros(time)?;
    from_unix_micros(micros)
}

/// 由 `DateTimeUtc` 转为微秒精度 `SystemTime`。
pub fn to_system_time(dt: DateTimeUtc) -> Result<SystemTime, TimeError> {
    let micros = to_unix_micros(dt)?;
    system_time_from_unix_micros(micros)
}

/// 严格解析带时区偏移或 `Z` 的 RFC 3339 字符串为微秒精度 `DateTimeUtc`。
pub fn parse_rfc3339(input: &str) -> Result<DateTimeUtc, TimeError> {
    let time = parse_system_time_rfc3339(input)?;
    from_system_time(time)
}

/// 宽松解析 RFC 3339、无时区空格分隔 ISO 时间（按 UTC）或 `YYYY-MM-DD`（按 UTC 零点）为微秒精度 `DateTimeUtc`。
pub fn parse_rfc3339_lenient(input: &str) -> Result<DateTimeUtc, TimeError> {
    let time = parse_system_time_rfc3339_lenient(input)?;
    from_system_time(time)
}

/// 将 `DateTimeUtc` 格式化为标准 UTC RFC 3339（截断至微秒、整秒省略小数、非零微秒去尾零、`Z` 结尾）。
pub fn format_rfc3339_utc(dt: DateTimeUtc) -> Result<String, TimeError> {
    let time = to_system_time(dt)?;
    format_system_time_rfc3339_utc(time)
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::time::{Duration, UNIX_EPOCH};

    fn dt_from_nanos(secs: i128, nanos: i128) -> DateTimeUtc {
        DateTimeUtc::from_unix_timestamp_nanos(secs * 1_000_000_000 + nanos)
            .expect("timestamp in range")
    }

    #[test]
    fn truncates_micros_and_converts_unix_and_system_time() {
        let raw = dt_from_nanos(1_797_069_600, 123_456_789);
        let truncated = truncate_micros(raw);
        assert_eq!(
            truncated.unix_timestamp_nanos(),
            1_797_069_600_123_456_000
        );
        assert_eq!(to_unix_secs(truncated), 1_797_069_600);
        assert_eq!(to_unix_micros(truncated).unwrap(), 1_797_069_600_123_456);
        assert_eq!(from_unix_micros(1_797_069_600_123_456).unwrap(), truncated);
        assert_eq!(
            from_unix_secs(1_797_069_600).unwrap(),
            dt_from_nanos(1_797_069_600, 0)
        );

        let neg = dt_from_nanos(-1, 500);
        let neg_trunc = truncate_micros(neg);
        assert_eq!(neg_trunc.unix_timestamp_nanos(), -1_000_000_000);

        let sys = UNIX_EPOCH + Duration::new(1_797_069_600, 123_456_789);
        let dt = from_system_time(sys).unwrap();
        assert_eq!(dt, truncated);
        assert_eq!(
            to_system_time(dt).unwrap(),
            UNIX_EPOCH + Duration::new(1_797_069_600, 123_456_000)
        );
    }

    #[test]
    fn parses_strict_and_lenient_rfc3339_and_formats_utc_z() {
        let dt = parse_rfc3339("2026-12-12T14:00:00.123456789+04:00").unwrap();
        assert_eq!(
            format_rfc3339_utc(dt).unwrap(),
            "2026-12-12T10:00:00.123456Z"
        );

        let whole = parse_rfc3339("2026-12-12T10:00:00.000000999Z").unwrap();
        assert_eq!(format_rfc3339_utc(whole).unwrap(), "2026-12-12T10:00:00Z");

        assert!(matches!(
            parse_rfc3339("2026-12-12 10:00:00"),
            Err(TimeError::InvalidTimestamp(_))
        ));
        assert!(matches!(
            parse_rfc3339("2026-12-12"),
            Err(TimeError::InvalidTimestamp(_))
        ));

        let lenient_space = parse_rfc3339_lenient("2026-12-12 10:00:00.120000").unwrap();
        assert_eq!(
            format_rfc3339_utc(lenient_space).unwrap(),
            "2026-12-12T10:00:00.12Z"
        );
        let lenient_date = parse_rfc3339_lenient("2026-12-12").unwrap();
        assert_eq!(
            format_rfc3339_utc(lenient_date).unwrap(),
            "2026-12-12T00:00:00Z"
        );
    }
}
