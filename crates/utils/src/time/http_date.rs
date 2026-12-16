//! RFC 9110 HTTP-date 格式化与解析，底层复用 `httpdate`。

use super::TimeError;
use std::time::{Duration, SystemTime, UNIX_EPOCH};

/// 将 `SystemTime` 格式化为 RFC 9110 IMF-fixdate（如 `Mon, 09 Nov 2026 00:00:00 GMT`）；早于 1970-01-01 返回 `None`。
pub fn format_http_date(time: SystemTime) -> Option<String> {
    time.duration_since(UNIX_EPOCH).ok()?;
    Some(httpdate::fmt_http_date(time))
}

/// 将非负 Unix 秒时间戳格式化为 RFC 9110 IMF-fixdate；负值或超出 `SystemTime` 范围返回 `None`。
pub fn format_http_date_unix_secs(unix_secs: i64) -> Option<String> {
    let secs = u64::try_from(unix_secs).ok()?;
    let time = UNIX_EPOCH.checked_add(Duration::from_secs(secs))?;
    format_http_date(time)
}

/// 解析 RFC 9110 / IMF-fixdate / RFC 850 / asctime 格式的 HTTP 日期头。
pub fn parse_http_date(input: &str) -> Result<SystemTime, TimeError> {
    httpdate::parse_http_date(input.trim())
        .map_err(|_| TimeError::InvalidTimestamp(input.trim().to_owned()))
}
