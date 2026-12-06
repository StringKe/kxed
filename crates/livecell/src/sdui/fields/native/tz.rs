//! 表单日期/日期时间选择器的时区双向换算：展示时区回显（UTC -> 本地墙钟）与提交反水合（本地墙钟 -> UTC）。

use crate::sdui::schema::{Closure, ClosureCtx};
use jiff::civil::{Date, DateTime};
use jiff::tz::{AmbiguousOffset, Offset, TimeZone, TimeZoneDatabase};
use jiff::Timestamp;
use serde_json::Value;
use std::sync::LazyLock;

static TZDB: LazyLock<TimeZoneDatabase> = LazyLock::new(TimeZoneDatabase::bundled);

/// 表单字段时区来源：跟随当前 `ViewerTimezone` 或显式指定 IANA 标识。
#[derive(Clone)]
pub(crate) enum TemporalTimezoneSource {
    Viewer,
    Explicit(Closure<String>),
}

/// 表单时区反水合粒度：仅 `Date`（Day 级）与 `DateTime` 参与换算。
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) enum TemporalTimezoneKind {
    Date,
    DateTime,
}

/// 挂载在 `Dehydrate` 上的时区转换配置。
#[derive(Clone)]
pub(crate) struct TemporalTimezone {
    pub(crate) source: TemporalTimezoneSource,
    pub(crate) kind: TemporalTimezoneKind,
}

impl TemporalTimezone {
    pub(crate) fn resolve_iana(&self, ctx: &ClosureCtx<'_>) -> String {
        resolve_iana(&self.source, ctx)
    }

    pub(crate) fn dehydrate_value(&self, value: Value, ctx: &ClosureCtx<'_>) -> Value {
        let Value::String(text) = &value else {
            return value;
        };
        let trimmed = text.trim();
        if trimmed.is_empty() {
            return value;
        }
        let iana = self.resolve_iana(ctx);
        let converted = match self.kind {
            TemporalTimezoneKind::DateTime => local_datetime_to_utc_iso(&iana, trimmed),
            TemporalTimezoneKind::Date => local_date_to_utc_iso(&iana, trimmed),
        };
        match converted {
            Some(utc) => Value::String(utc),
            None => value,
        }
    }
}

/// 解析当前上下文中的规范 IANA 时区标识。
pub(crate) fn resolve_iana(source: &TemporalTimezoneSource, ctx: &ClosureCtx<'_>) -> String {
    match source {
        TemporalTimezoneSource::Viewer => current_viewer_iana(),
        TemporalTimezoneSource::Explicit(closure) => {
            let raw = closure.get(ctx);
            normalize_iana_or_utc(&raw)
        }
    }
}

/// 将带时区的 UTC/ISO 字符串转换为目标时区墙钟 `YYYY-MM-DDTHH:MM[:SS]`；无时区串返回 `None`（防二次换算）。
pub(crate) fn utc_iso_to_local_datetime(
    iana: &str,
    input: &str,
    include_seconds: bool,
) -> Option<String> {
    let ts = parse_zoned_instant(input)?;
    let zone = lookup_tz(iana);
    let dt = zone.to_datetime(ts);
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

/// 将带时区的 UTC/ISO 字符串转换为目标时区本地日期 `YYYY-MM-DD`；无时区串返回 `None`。
pub(crate) fn utc_iso_to_local_date(iana: &str, input: &str) -> Option<String> {
    let ts = parse_zoned_instant(input)?;
    let d = lookup_tz(iana).to_datetime(ts).date();
    Some(format!("{:04}-{:02}-{:02}", d.year(), d.month(), d.day()))
}

/// 将目标时区本地墙钟日期时间转换为标准 UTC RFC3339（`...Z`）；已带时区则幂等归一。
pub(crate) fn local_datetime_to_utc_iso(iana: &str, input: &str) -> Option<String> {
    let trimmed = input.trim();
    if let Some(ts) = parse_zoned_instant(trimmed) {
        return Some(format_utc_iso(ts));
    }
    let normalized = trimmed.replace(' ', "T");
    let wall = normalized.parse::<DateTime>().ok()?;
    let zdt = lookup_tz(iana)
        .to_ambiguous_zoned_datetime(wall)
        .compatible()
        .ok()?;
    Some(format_utc_iso(zdt.timestamp()))
}

/// 将目标时区本地日期 `YYYY-MM-DD` 转换为当日起始时刻的 UTC RFC3339；已带时区则幂等归一。
pub(crate) fn local_date_to_utc_iso(iana: &str, input: &str) -> Option<String> {
    let trimmed = input.trim();
    if let Some(ts) = parse_zoned_instant(trimmed) {
        return Some(format_utc_iso(ts));
    }
    let date = trimmed.parse::<Date>().ok()?;
    let zone = lookup_tz(iana);
    let midnight = date.at(0, 0, 0, 0);
    let ambiguous = zone.to_ambiguous_zoned_datetime(midnight);
    let ts = match ambiguous.offset() {
        AmbiguousOffset::Unambiguous { .. } | AmbiguousOffset::Fold { .. } => {
            ambiguous.earlier().ok()?.timestamp()
        }
        AmbiguousOffset::Gap { before, .. } => {
            let before_ts = before.to_timestamp(midnight).ok()?;
            if let Some(t) = zone.preceding(before_ts).next() {
                if zone.to_datetime(t.timestamp()).date() == date {
                    return Some(format_utc_iso(t.timestamp()));
                }
            }
            ambiguous.compatible().ok()?.timestamp()
        }
    };
    Some(format_utc_iso(ts))
}

#[cfg(feature = "fly")]
fn current_viewer_iana() -> String {
    crate::fly::panel::ViewerTimezone::current()
        .as_str()
        .to_owned()
}

#[cfg(not(feature = "fly"))]
fn current_viewer_iana() -> String {
    "UTC".to_owned()
}

#[cfg(feature = "fly")]
fn normalize_iana_or_utc(raw: &str) -> String {
    crate::fly::panel::ViewerTimezone::normalize_iana(raw).unwrap_or_else(|_| "UTC".to_owned())
}

#[cfg(not(feature = "fly"))]
fn normalize_iana_or_utc(raw: &str) -> String {
    let trimmed = raw.trim();
    TZDB.get(trimmed)
        .ok()
        .and_then(|z| z.iana_name().map(str::to_owned))
        .unwrap_or_else(|| "UTC".to_owned())
}

fn lookup_tz(iana: &str) -> TimeZone {
    TZDB.get(iana).unwrap_or(TimeZone::UTC)
}

fn parse_zoned_instant(text: &str) -> Option<Timestamp> {
    let trimmed = text.trim();
    if trimmed.is_empty() {
        return None;
    }
    let normalized = if trimmed.contains(' ') && !trimmed.contains('T') {
        trimmed.replacen(' ', "T", 1)
    } else {
        trimmed.to_owned()
    };
    normalized.parse::<Timestamp>().ok()
}

fn format_utc_iso(ts: Timestamp) -> String {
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
