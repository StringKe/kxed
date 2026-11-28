//! 时刻与日期的换算。表里的时刻是 `DateTimeUtc`（`time::OffsetDateTime` 的 RFC 3339 包装），统计按 UTC 自然日切分，单号里的日期同样取 UTC。

use kxed::plugins::seaorm::audit::DateTimeUtc;
pub use kxed::plugins::seaorm::sea_orm::sea_query::value::prelude::time;
use time::{Date, Duration};

pub fn now() -> DateTimeUtc {
    DateTimeUtc::now_utc()
}

pub fn shift(at: DateTimeUtc, by: Duration) -> DateTimeUtc {
    DateTimeUtc(at.0 + by)
}

pub fn days(n: i64) -> Duration {
    Duration::days(n)
}

pub fn hours(n: i64) -> Duration {
    Duration::hours(n)
}

pub fn minutes(n: i64) -> Duration {
    Duration::minutes(n)
}

pub fn day(at: &DateTimeUtc) -> Date {
    at.0.date()
}

pub fn start_of(date: Date) -> DateTimeUtc {
    DateTimeUtc(date.midnight().assume_utc())
}

/// 表格与详情读的 RFC 3339 文本，`DateColumn` 与 `TimelineItem` 据此按查看者时区显示。
pub fn iso(at: &DateTimeUtc) -> String {
    at.to_rfc3339_auto_si()
}

/// 单号里的日期段，例如 `20261122`。
pub fn compact(at: &DateTimeUtc) -> String {
    let date = at.0.date();
    format!(
        "{:04}{:02}{:02}",
        date.year(),
        u8::from(date.month()),
        date.day()
    )
}

pub fn ymd(date: Date) -> String {
    format!(
        "{:04}-{:02}-{:02}",
        date.year(),
        u8::from(date.month()),
        date.day()
    )
}

/// 趋势图横轴的日期标签，例如 `11-22`。
pub fn month_day(date: Date) -> String {
    format!("{:02}-{:02}", u8::from(date.month()), date.day())
}
