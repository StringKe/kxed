//! 基于 `jiff` 的后端时区计算原语：自然日 UTC 半开区间、服务端格式化与表单本地/UTC 双向换算。

use super::{alias, TimezoneError, ViewerTimezone};
use jiff::civil::{Date, DateTime};
use jiff::tz::{AmbiguousOffset, Offset, TimeZone};
use jiff::Timestamp;

/// UTC 半开时间区间 `[start, end)`，供日报、对账与 Rollups 按业务/展示时区切自然日统计使用。
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub struct UtcRange {
    start: Timestamp,
    end: Timestamp,
}

impl UtcRange {
    pub const fn new(start: Timestamp, end: Timestamp) -> Self {
        Self { start, end }
    }

    pub const fn start_timestamp(&self) -> Timestamp {
        self.start
    }

    pub const fn end_timestamp(&self) -> Timestamp {
        self.end
    }

    pub fn start_unix_secs(&self) -> i64 {
        self.start.as_second()
    }

    pub fn end_unix_secs(&self) -> i64 {
        self.end.as_second()
    }

    pub fn start_unix_ms(&self) -> i64 {
        self.start.as_millisecond()
    }

    pub fn end_unix_ms(&self) -> i64 {
        self.end.as_millisecond()
    }

    pub fn start_iso(&self) -> String {
        format_utc_iso(self.start)
    }

    pub fn end_iso(&self) -> String {
        format_utc_iso(self.end)
    }

    /// 判定给定时刻是否落在 `[start, end)` 半开区间内。
    pub fn contains(&self, ts: Timestamp) -> bool {
        self.start <= ts && ts < self.end
    }
}

impl ViewerTimezone {
    /// 获取对应的 `jiff::tz::TimeZone`。
    pub fn to_jiff(&self) -> TimeZone {
        alias::lookup_tz(self.as_str())
    }

    /// 单个自然日 `YYYY-MM-DD` 转 UTC 半开区间 `[start, end)`，正确处理 DST 春跳/秋回与子夜跳变。
    pub fn day_utc_range(&self, date: &str) -> Result<UtcRange, TimezoneError> {
        self.date_range_utc(date, date)
    }

    /// 闭区间自然日 `start_date..=end_date`（`YYYY-MM-DD`）转 UTC 半开区间 `[start, end)`。
    pub fn date_range_utc(
        &self,
        start_date: &str,
        end_date: &str,
    ) -> Result<UtcRange, TimezoneError> {
        let start_d = parse_civil_date(start_date)?;
        let end_d = parse_civil_date(end_date)?;
        if start_d > end_d {
            return Err(TimezoneError(format!(
                "start date {start_date} is after end date {end_date}"
            )));
        }
        let next_d = end_d
            .tomorrow()
            .map_err(|_| TimezoneError(format!("date out of range: {end_date}")))?;
        let tz = self.to_jiff();
        let start = start_of_day_utc(&tz, start_d)?;
        let end = start_of_day_utc(&tz, next_d)?;
        Ok(UtcRange::new(start, end))
    }

    /// 按当前时区格式化 Unix 秒时间戳为 `YYYY-MM-DD HH:mm:ss`（供 CSV/XLSX 导出与图表使用）。
    pub fn format_datetime(&self, unix_secs: i64) -> String {
        let Ok(ts) = Timestamp::from_second(unix_secs) else {
            return unix_secs.to_string();
        };
        format_civil_datetime(self.to_jiff().to_datetime(ts))
    }

    /// 按当前时区格式化 Unix 秒时间戳为 `YYYY-MM-DD`。
    pub fn format_date(&self, unix_secs: i64) -> String {
        let Ok(ts) = Timestamp::from_second(unix_secs) else {
            return unix_secs.to_string();
        };
        format_civil_date(self.to_jiff().to_datetime(ts).date())
    }

    /// 按当前时区格式化 Unix 毫秒时间戳为 `YYYY-MM-DD HH:mm:ss`。
    pub fn format_millis(&self, unix_ms: i64) -> String {
        let Ok(ts) = Timestamp::from_millisecond(unix_ms) else {
            return unix_ms.to_string();
        };
        format_civil_datetime(self.to_jiff().to_datetime(ts))
    }

    /// 解析带时区标记的 ISO 8601 字符串并按当前时区格式化为 `YYYY-MM-DD HH:mm:ss`。
    pub fn format_iso(&self, iso: &str) -> Result<String, TimezoneError> {
        let ts = parse_zoned_instant(iso)?;
        Ok(format_civil_datetime(self.to_jiff().to_datetime(ts)))
    }

    /// 按 `strftime` 模板在当前时区格式化 Unix 秒时间戳（供图表轴与自定义导出列使用）。
    pub fn format_strftime(&self, unix_secs: i64, fmt: &str) -> Result<String, TimezoneError> {
        let ts = Timestamp::from_second(unix_secs)
            .map_err(|_| TimezoneError(format!("unix timestamp out of range: {unix_secs}")))?;
        let zdt = ts.to_zoned_datetime(self.to_jiff());
        jiff::fmt::strtime::format(fmt, &zdt)
            .map_err(|err| TimezoneError(format!("invalid strftime format `{fmt}`: {err}")))
    }

    /// 将带时区的 UTC/ISO 时刻转换为本时区表单回显墙钟 `YYYY-MM-DDTHH:MM[:SS]`。
    pub fn utc_iso_to_local_datetime(
        &self,
        utc_iso: &str,
        include_seconds: bool,
    ) -> Option<String> {
        let ts = parse_zoned_instant(utc_iso).ok()?;
        let dt = self.to_jiff().to_datetime(ts);
        if include_seconds || dt.second() != 0 {
            Some(format!(
                "{:04}-{:02}-{:02}T{:02}:{:02}:{:02}",
                dt.year(),
                dt.month(),
                dt.day(),
                dt.hour(),
                dt.minute(),
                dt.second()
            ))
        } else {
            Some(format!(
                "{:04}-{:02}-{:02}T{:02}:{:02}",
                dt.year(),
                dt.month(),
                dt.day(),
                dt.hour(),
                dt.minute()
            ))
        }
    }

    /// 将带时区的 UTC/ISO 时刻转换为本时区本地日历日期 `YYYY-MM-DD`。
    pub fn utc_iso_to_local_date(&self, utc_iso: &str) -> Option<String> {
        let ts = parse_zoned_instant(utc_iso).ok()?;
        Some(format_civil_date(self.to_jiff().to_datetime(ts).date()))
    }

    /// 将本时区墙钟日期时间转换为标准 UTC RFC3339（`...Z`）；已带时区则幂等归一。
    pub fn local_datetime_to_utc_iso(&self, input: &str) -> Result<String, TimezoneError> {
        let trimmed = input.trim();
        if let Ok(ts) = parse_zoned_instant(trimmed) {
            return Ok(format_utc_iso(ts));
        }
        let wall = parse_naive_datetime(trimmed)?;
        let zdt = self
            .to_jiff()
            .to_ambiguous_zoned_datetime(wall)
            .compatible()
            .map_err(|err| {
                TimezoneError(format!("cannot resolve local datetime `{input}`: {err}"))
            })?;
        Ok(format_utc_iso(zdt.timestamp()))
    }

    /// 将本时区本地日期 `YYYY-MM-DD` 转换为当日起始时刻的标准 UTC RFC3339；已带时区则幂等归一。
    pub fn local_date_to_utc_iso(&self, input: &str) -> Result<String, TimezoneError> {
        let trimmed = input.trim();
        if let Ok(ts) = parse_zoned_instant(trimmed) {
            return Ok(format_utc_iso(ts));
        }
        let date = parse_civil_date(trimmed)?;
        let start = start_of_day_utc(&self.to_jiff(), date)?;
        Ok(format_utc_iso(start))
    }
}

/// 计算自然日 `date` 在 `tz` 下的首个真实 UTC 时刻：秋回重复取早、春跳跨越子夜取跃迁后首个时刻。
pub(super) fn start_of_day_utc(tz: &TimeZone, date: Date) -> Result<Timestamp, TimezoneError> {
    let midnight = date.at(0, 0, 0, 0);
    let ambiguous = tz.to_ambiguous_zoned_datetime(midnight);
    match ambiguous.offset() {
        AmbiguousOffset::Unambiguous { .. } | AmbiguousOffset::Fold { .. } => ambiguous
            .earlier()
            .map(|zdt| zdt.timestamp())
            .map_err(|err| TimezoneError(format!("start_of_day failed for {date}: {err}"))),
        AmbiguousOffset::Gap { before, .. } => {
            // 跳过子夜的春跳（如 00:00->01:00 或 23:30->00:30）：取跃迁瞬间的精确 UTC 时刻。
            let before_ts = before
                .to_timestamp(midnight)
                .map_err(|err| TimezoneError(format!("gap before failed for {date}: {err}")))?;
            if let Some(transition) = tz.preceding(before_ts).next() {
                if tz.to_datetime(transition.timestamp()).date() == date {
                    return Ok(transition.timestamp());
                }
            }
            if let Some(transition) = tz.following(before_ts).next() {
                if tz.to_datetime(transition.timestamp()).date() == date {
                    return Ok(transition.timestamp());
                }
            }
            ambiguous
                .compatible()
                .map(|zdt| zdt.timestamp())
                .map_err(|err| TimezoneError(format!("gap compatible failed for {date}: {err}")))
        }
    }
}

pub(super) fn parse_civil_date(text: &str) -> Result<Date, TimezoneError> {
    text.trim()
        .parse::<Date>()
        .map_err(|_| TimezoneError(format!("invalid civil date: {text}")))
}

fn parse_naive_datetime(text: &str) -> Result<DateTime, TimezoneError> {
    let normalized = text.trim().replace(' ', "T");
    normalized
        .parse::<DateTime>()
        .map_err(|_| TimezoneError(format!("invalid local datetime: {text}")))
}

pub(crate) fn parse_zoned_instant(text: &str) -> Result<Timestamp, TimezoneError> {
    let trimmed = text.trim();
    if trimmed.is_empty() {
        return Err(TimezoneError(text.to_owned()));
    }
    let normalized = if trimmed.contains(' ') && !trimmed.contains('T') {
        trimmed.replacen(' ', "T", 1)
    } else {
        trimmed.to_owned()
    };
    normalized
        .parse::<Timestamp>()
        .map_err(|_| TimezoneError(format!("invalid zoned timestamp: {text}")))
}

pub(crate) fn format_utc_iso(ts: Timestamp) -> String {
    let dt = Offset::UTC.to_datetime(ts);
    let ms = ts.subsec_nanosecond() / 1_000_000;
    if ms == 0 {
        format!(
            "{:04}-{:02}-{:02}T{:02}:{:02}:{:02}Z",
            dt.year(),
            dt.month(),
            dt.day(),
            dt.hour(),
            dt.minute(),
            dt.second()
        )
    } else {
        format!(
            "{:04}-{:02}-{:02}T{:02}:{:02}:{:02}.{:03}Z",
            dt.year(),
            dt.month(),
            dt.day(),
            dt.hour(),
            dt.minute(),
            dt.second(),
            ms.unsigned_abs()
        )
    }
}

fn format_civil_datetime(dt: DateTime) -> String {
    format!(
        "{:04}-{:02}-{:02} {:02}:{:02}:{:02}",
        dt.year(),
        dt.month(),
        dt.day(),
        dt.hour(),
        dt.minute(),
        dt.second()
    )
}

fn format_civil_date(d: Date) -> String {
    format!("{:04}-{:02}-{:02}", d.year(), d.month(), d.day())
}
