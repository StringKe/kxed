//! 日期区间快捷预设与展示时区半开区间 `[from, until+1d)` 计算。纯公历算术，不依赖外部时区库。

use std::time::{SystemTime, UNIX_EPOCH};

/// 内置业务日期快捷预设。
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum DateRangePreset {
    Today,
    Yesterday,
    Last7Days,
    Last30Days,
    ThisMonth,
    LastMonth,
}

impl DateRangePreset {
    /// 全部内置业务快捷预设：今日、昨日、近7天、近30天、本月、上月。
    pub const fn builtin() -> [Self; 6] {
        [
            Self::Today,
            Self::Yesterday,
            Self::Last7Days,
            Self::Last30Days,
            Self::ThisMonth,
            Self::LastMonth,
        ]
    }

    pub const fn key(self) -> &'static str {
        match self {
            Self::Today => "today",
            Self::Yesterday => "yesterday",
            Self::Last7Days => "last_7_days",
            Self::Last30Days => "last_30_days",
            Self::ThisMonth => "this_month",
            Self::LastMonth => "last_month",
        }
    }

    pub const fn i18n_key(self) -> &'static str {
        match self {
            Self::Today => "sdui-range-preset-today",
            Self::Yesterday => "sdui-range-preset-yesterday",
            Self::Last7Days => "sdui-range-preset-last-7-days",
            Self::Last30Days => "sdui-range-preset-last-30-days",
            Self::ThisMonth => "sdui-range-preset-this-month",
            Self::LastMonth => "sdui-range-preset-last-month",
        }
    }

    pub fn label(self, locale: &str) -> &'static str {
        let zh = locale.to_ascii_lowercase().starts_with("zh");
        match (self, zh) {
            (Self::Today, true) => "今日",
            (Self::Yesterday, true) => "昨日",
            (Self::Last7Days, true) => "近 7 天",
            (Self::Last30Days, true) => "近 30 天",
            (Self::ThisMonth, true) => "本月",
            (Self::LastMonth, true) => "上月",
            (Self::Today, false) => "Today",
            (Self::Yesterday, false) => "Yesterday",
            (Self::Last7Days, false) => "Last 7 days",
            (Self::Last30Days, false) => "Last 30 days",
            (Self::ThisMonth, false) => "This month",
            (Self::LastMonth, false) => "Last month",
        }
    }

    /// 给定展示时区的「今天」`(year, month, day)`，返回闭区间起止日期 `(from, until)`（`YYYY-MM-DD`）。
    pub fn resolve_on(self, year: i32, month: u32, day: u32) -> (String, String) {
        let today = days_from_civil(year, month, day);
        let (start, end) = match self {
            Self::Today => (today, today),
            Self::Yesterday => (today - 1, today - 1),
            Self::Last7Days => (today - 6, today),
            Self::Last30Days => (today - 29, today),
            Self::ThisMonth => (days_from_civil(year, month, 1), today),
            Self::LastMonth => {
                let (py, pm) = if month == 1 {
                    (year - 1, 12)
                } else {
                    (year, month - 1)
                };
                let first = days_from_civil(py, pm, 1);
                let last = days_from_civil(py, pm, days_in_month(py, pm));
                (first, last)
            }
        };
        let (sy, sm, sd) = civil_from_days(start);
        let (ey, em, ed) = civil_from_days(end);
        (format_ymd(sy, sm, sd), format_ymd(ey, em, ed))
    }
}

/// 按展示时区日期解析出的半开区间 `[from, until_exclusive)`。
/// 表单与 URL 展示闭区间 `from..=until`，数据库查询使用 `col >= from AND col < until_exclusive`（即 `until + 1d`）避免漏掉当日末尾毫秒。
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct DateRangeBounds {
    pub from: Option<String>,
    pub until: Option<String>,
    pub until_exclusive: Option<String>,
    pub tz_offset_minutes: i32,
    pub iana_timezone: Option<String>,
}

impl DateRangeBounds {
    pub fn is_empty(&self) -> bool {
        self.from.is_none() && self.until.is_none()
    }

    /// 起始闭端在展示时区零点的 RFC 3339 时间戳；声明 IANA 时区时按精确 DST 转 UTC `...Z`。
    #[allow(clippy::wrong_self_convention)]
    pub fn from_rfc3339(&self) -> Option<String> {
        if let Some(iana) = self.iana_timezone.as_deref() {
            return self
                .from
                .as_deref()
                .and_then(|ymd| local_date_midnight_utc_iso(iana, ymd));
        }
        self.from
            .as_deref()
            .map(|ymd| format_midnight_rfc3339(ymd, self.tz_offset_minutes))
    }

    /// 排他上界（`until + 1d`）在展示时区零点的 RFC 3339 时间戳；声明 IANA 时区时按精确 DST 转 UTC `...Z`。
    pub fn until_exclusive_rfc3339(&self) -> Option<String> {
        if let Some(iana) = self.iana_timezone.as_deref() {
            return self
                .until_exclusive
                .as_deref()
                .and_then(|ymd| local_date_midnight_utc_iso(iana, ymd));
        }
        self.until_exclusive
            .as_deref()
            .map(|ymd| format_midnight_rfc3339(ymd, self.tz_offset_minutes))
    }

    /// 起始闭端换算为标准 UTC RFC 3339（`...Z`），供数据库 UTC 索引范围查询 `WHERE col >= start_utc`。
    #[allow(clippy::wrong_self_convention)]
    pub fn from_utc_rfc3339(&self) -> Option<String> {
        if let Some(iana) = self.iana_timezone.as_deref() {
            return self
                .from
                .as_deref()
                .and_then(|ymd| local_date_midnight_utc_iso(iana, ymd));
        }
        self.from
            .as_deref()
            .and_then(|ymd| offset_midnight_utc_iso(ymd, self.tz_offset_minutes))
    }

    /// 排他上界（`until + 1d`）换算为标准 UTC RFC 3339（`...Z`），供 `WHERE col < end_utc`。
    pub fn until_exclusive_utc_rfc3339(&self) -> Option<String> {
        if let Some(iana) = self.iana_timezone.as_deref() {
            return self
                .until_exclusive
                .as_deref()
                .and_then(|ymd| local_date_midnight_utc_iso(iana, ymd));
        }
        self.until_exclusive
            .as_deref()
            .and_then(|ymd| offset_midnight_utc_iso(ymd, self.tz_offset_minutes))
    }
}

/// 按 `SystemTime` 与 IANA 时区标识计算「今日」公历日期 `(year, month, day)`（精确含 DST）。
pub(crate) fn today_in_iana(now: SystemTime, iana: &str) -> Option<(i32, u32, u32)> {
    let secs = match now.duration_since(UNIX_EPOCH) {
        Ok(d) => d.as_secs() as i64,
        Err(e) => -(e.duration().as_secs() as i64),
    };
    let ts = jiff::Timestamp::from_second(secs).ok()?;
    let zone = jiff::tz::TimeZoneDatabase::bundled().get(iana).ok()?;
    let d = zone.to_datetime(ts).date();
    Some((
        i32::from(d.year()),
        u32::from(d.month().unsigned_abs()),
        u32::from(d.day().unsigned_abs()),
    ))
}

fn local_date_midnight_utc_iso(iana: &str, ymd: &str) -> Option<String> {
    crate::sdui::fields::native::tz::local_date_to_utc_iso(iana, ymd)
}

fn offset_midnight_utc_iso(ymd: &str, tz_offset_minutes: i32) -> Option<String> {
    let (y, m, d) = parse_ymd(ymd)?;
    let secs = days_from_civil(y, m, d) * 86_400 - i64::from(tz_offset_minutes) * 60;
    let ts = jiff::Timestamp::from_second(secs).ok()?;
    let dt = jiff::tz::Offset::UTC.to_datetime(ts);
    Some(format!(
        "{:04}-{:02}-{:02}T{:02}:{:02}:{:02}Z",
        dt.year(),
        dt.month(),
        dt.day(),
        dt.hour(),
        dt.minute(),
        dt.second()
    ))
}

/// 按 `SystemTime` 与展示时区分钟偏移计算「今日」公历日期 `(year, month, day)`。
pub fn today_in_offset(now: SystemTime, tz_offset_minutes: i32) -> (i32, u32, u32) {
    let secs = match now.duration_since(UNIX_EPOCH) {
        Ok(d) => d.as_secs() as i64,
        Err(e) => -(e.duration().as_secs() as i64),
    };
    let shifted = secs + i64::from(tz_offset_minutes) * 60;
    let days = shifted.div_euclid(86_400);
    civil_from_days(days)
}

/// 将合法 `YYYY-MM-DD` 日期加 1 天，非法日期返回 `None`。
pub fn next_day_ymd(ymd: &str) -> Option<String> {
    let (y, m, d) = parse_ymd(ymd)?;
    let (ny, nm, nd) = civil_from_days(days_from_civil(y, m, d) + 1);
    Some(format_ymd(ny, nm, nd))
}

pub(crate) fn parse_ymd(raw: &str) -> Option<(i32, u32, u32)> {
    let mut parts = raw.trim().split('-');
    let y: i32 = parts.next()?.parse().ok()?;
    let m: u32 = parts.next()?.parse().ok()?;
    let d: u32 = parts.next()?.parse().ok()?;
    if parts.next().is_some() || !(1..=12).contains(&m) || d == 0 || d > days_in_month(y, m) {
        return None;
    }
    Some((y, m, d))
}

pub(crate) fn format_ymd(year: i32, month: u32, day: u32) -> String {
    format!("{year:04}-{month:02}-{day:02}")
}

fn format_midnight_rfc3339(ymd: &str, tz_offset_minutes: i32) -> String {
    if tz_offset_minutes == 0 {
        return format!("{ymd}T00:00:00Z");
    }
    let sign = if tz_offset_minutes >= 0 { '+' } else { '-' };
    let abs = tz_offset_minutes.unsigned_abs();
    let hours = abs / 60;
    let mins = abs % 60;
    format!("{ymd}T00:00:00{sign}{hours:02}:{mins:02}")
}

const fn is_leap(year: i32) -> bool {
    (year % 4 == 0 && year % 100 != 0) || year % 400 == 0
}

const fn days_in_month(year: i32, month: u32) -> u32 {
    match month {
        1 | 3 | 5 | 7 | 8 | 10 | 12 => 31,
        4 | 6 | 9 | 11 => 30,
        2 if is_leap(year) => 29,
        2 => 28,
        _ => 0,
    }
}

/// Howard Hinnant 公历转 Unix 天数（1970-01-01 为 0）。
fn days_from_civil(year: i32, month: u32, day: u32) -> i64 {
    let y = i64::from(year) - i64::from(month <= 2);
    let era = y.div_euclid(400);
    let yoe = y - era * 400;
    let m = i64::from(month);
    let doy = (153 * (m + if m > 2 { -3 } else { 9 }) + 2) / 5 + i64::from(day) - 1;
    let doe = yoe * 365 + yoe / 4 - yoe / 100 + doy;
    era * 146_097 + doe - 719_468
}

/// Howard Hinnant Unix 天数转公历 `(year, month, day)`。
fn civil_from_days(days: i64) -> (i32, u32, u32) {
    let z = days + 719_468;
    let era = z.div_euclid(146_097);
    let doe = z - era * 146_097;
    let yoe = (doe - doe / 1460 + doe / 36524 - doe / 146_096) / 365;
    let y = yoe + era * 400;
    let doy = doe - (365 * yoe + yoe / 4 - yoe / 100);
    let mp = (5 * doy + 2) / 153;
    let d = doy - (153 * mp + 2) / 5 + 1;
    let m = mp + if mp < 10 { 3 } else { -9 };
    let year = y + i64::from(m <= 2);
    (year as i32, m as u32, d as u32)
}
