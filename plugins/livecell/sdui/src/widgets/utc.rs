//! 卡片里的时刻一律收 `SystemTime`，在这里换成 Unix 毫秒与 UTC 文本；schema 层不带时区库，
//! 按查看者时区显示交给 browser runtime 的 `data-livecell-local-time` 改写。

use std::time::{SystemTime, UNIX_EPOCH};

/// 时刻距 Unix 纪元的毫秒数，纪元之前为负，超出 `i64` 的部分饱和。
pub(super) fn unix_millis(time: SystemTime) -> i64 {
    let saturate = |millis: u128| i64::try_from(millis).unwrap_or(i64::MAX);
    match time.duration_since(UNIX_EPOCH) {
        Ok(since) => saturate(since.as_millis()),
        Err(before) => -saturate(before.duration().as_millis()),
    }
}

/// 时刻写成 RFC 3339 的 UTC 秒，供 `<time datetime>` 使用。
pub fn iso_utc(time: SystemTime) -> String {
    let (date, clock) = civil_utc(time);
    format!("{date}T{clock}Z")
}

/// 写到分钟的 `<time>` 机器读值与回退文本，例如 `2026-10-19T10:42Z` 与 `2026-10-19 10:42 UTC`。
/// 两者同为分钟精度：runtime 只在机器读值带秒时写秒，首屏文本与改写后的文本因此同形。
pub(super) fn minute_utc(time: SystemTime) -> (String, String) {
    let (date, clock) = civil_utc(time);
    let minute = &clock[..5];
    (format!("{date}T{minute}Z"), format!("{date} {minute} UTC"))
}

/// UTC 的 `YYYY-MM-DD` 与 `HH:mm:ss`。
fn civil_utc(time: SystemTime) -> (String, String) {
    let seconds = unix_millis(time).div_euclid(1000);
    let days = seconds.div_euclid(86_400);
    let clock = seconds.rem_euclid(86_400);
    let (year, month, day) = civil_from_days(days);
    (
        format!("{year:04}-{month:02}-{day:02}"),
        format!(
            "{:02}:{:02}:{:02}",
            clock / 3600,
            (clock % 3600) / 60,
            clock % 60
        ),
    )
}

/// Howard Hinnant 的 days-from-civil 逆算法，按 400 年周期换算，覆盖负年份。
fn civil_from_days(days: i64) -> (i64, i64, i64) {
    let z = days + 719_468;
    let era = z.div_euclid(146_097);
    let day_of_era = z.rem_euclid(146_097);
    let year_of_era =
        (day_of_era - day_of_era / 1460 + day_of_era / 36_524 - day_of_era / 146_096) / 365;
    let day_of_year = day_of_era - (365 * year_of_era + year_of_era / 4 - year_of_era / 100);
    let shifted_month = (5 * day_of_year + 2) / 153;
    let day = day_of_year - (153 * shifted_month + 2) / 5 + 1;
    let month = if shifted_month < 10 {
        shifted_month + 3
    } else {
        shifted_month - 9
    };
    let year = year_of_era + era * 400 + i64::from(month <= 2);
    (year, month, day)
}
