//! 时刻文本：命令输出只写到秒，与配置里能写回的 RFC 3339 保持同一读法。

use jiff::Timestamp;
use std::fmt;
use std::time::SystemTime;

/// 格式化为 `Z` 结尾、整秒精度的 UTC RFC 3339 时刻（丢弃亚秒部分）。
pub fn format_rfc3339_seconds(at: SystemTime) -> Rfc3339Seconds {
    Rfc3339Seconds(at)
}

/// 实现 `Display` 的整秒精度 UTC RFC 3339 时刻包装类型。
pub struct Rfc3339Seconds(SystemTime);

impl fmt::Display for Rfc3339Seconds {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        let timestamp = Timestamp::try_from(self.0).map_err(|_| fmt::Error)?;
        let seconds = Timestamp::from_second(timestamp.as_second()).map_err(|_| fmt::Error)?;
        f.write_str(&seconds.to_string())
    }
}

#[cfg(test)]
mod tests {
    use super::format_rfc3339_seconds;
    use std::time::{Duration, UNIX_EPOCH};

    #[test]
    fn timestamps_are_utc_to_the_second() {
        let at = UNIX_EPOCH + Duration::new(1_790_000_000, 789_000_000);
        assert_eq!(
            format_rfc3339_seconds(at).to_string(),
            "2026-09-21T14:13:20Z"
        );
        assert_eq!(
            format_rfc3339_seconds(UNIX_EPOCH).to_string(),
            "1970-01-01T00:00:00Z"
        );
    }
}
