//! 统一时间显示组件：全仓唯一权威的 `<time>` 渲染入口。
//! 传输严格用 UTC（`datetime="...Z"`），正文按当前业务时区无偏移输出，悬停 `title` 为 `YYYY-MM-DD HH:mm:ss UTC±HH:MM`。

use crate::sdui::value::standard_date_time;
use crate::sdui::{RenderSink, RenderSsr};
use jiff::tz::{Offset, TimeZone};
use jiff::Timestamp;
use std::time::SystemTime;

/// `<time>` 正文显示样式。
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub enum TimeStyle {
    #[default]
    DateTime,
    DateTimeMillis,
    DateTimeMinute,
    Date,
    Relative,
}

impl TimeStyle {
    fn local_time_attr(self) -> &'static str {
        match self {
            Self::DateTime | Self::DateTimeMinute => "datetime",
            Self::DateTimeMillis => "datetime-ms",
            Self::Date => "date",
            Self::Relative => "relative",
        }
    }
}

#[derive(Clone, Debug, PartialEq, Eq)]
enum TimeZoneMode {
    ViewerContext,
    Explicit(Option<String>),
    FixedUtc,
}

/// 统一时间显示组件，构造带标准 `datetime`、本地化正文、`title` 与前端对齐属性的 `<time>` 元素。
#[derive(Clone, Debug)]
pub struct TimeDisplay {
    machine: String,
    timestamp: Option<Timestamp>,
    style: TimeStyle,
    tz_mode: TimeZoneMode,
    tooltip: Option<bool>,
    custom_text: Option<String>,
    calendar_date: bool,
    calendar_business_tz: bool,
}

impl TimeDisplay {
    pub fn unix_secs(unix_secs: i64) -> Self {
        let timestamp = Timestamp::from_second(unix_secs).ok();
        let machine = timestamp
            .map(format_utc_iso)
            .unwrap_or_else(|| unix_secs.to_string());
        Self::from_parts(machine, timestamp)
    }

    pub fn system_time(time: SystemTime) -> Self {
        let timestamp = Timestamp::try_from(time).ok();
        let machine = timestamp.map(format_utc_iso).unwrap_or_default();
        Self::from_parts(machine, timestamp)
    }

    pub fn iso(iso: impl Into<String>) -> Self {
        let machine = iso.into();
        let timestamp = parse_zoned_timestamp(&machine);
        Self::from_parts(machine, timestamp)
    }

    fn from_parts(machine: String, timestamp: Option<Timestamp>) -> Self {
        Self {
            machine,
            timestamp,
            style: TimeStyle::DateTime,
            tz_mode: TimeZoneMode::ViewerContext,
            tooltip: None,
            custom_text: None,
            calendar_date: false,
            calendar_business_tz: false,
        }
    }

    pub fn style(mut self, style: TimeStyle) -> Self {
        self.style = style;
        self
    }

    pub fn minute_precision(mut self) -> Self {
        self.style = TimeStyle::DateTimeMinute;
        if let Some(ts) = self.timestamp {
            self.machine = format_utc_iso_minute(ts);
        }
        self
    }

    pub fn time_zone(mut self, tz: Option<&str>) -> Self {
        self.tz_mode = TimeZoneMode::Explicit(tz.map(str::to_owned));
        self
    }

    pub fn utc(mut self) -> Self {
        self.tz_mode = TimeZoneMode::FixedUtc;
        self
    }

    pub fn with_tooltip(mut self) -> Self {
        self.tooltip = Some(true);
        self
    }

    pub fn without_tooltip(mut self) -> Self {
        self.tooltip = Some(false);
        self
    }

    pub fn custom_text(mut self, text: impl Into<String>) -> Self {
        self.custom_text = Some(text.into());
        self
    }

    pub fn calendar_date(mut self) -> Self {
        self.calendar_date = true;
        self
    }

    pub fn with_business_tz_annotation(mut self) -> Self {
        self.calendar_business_tz = true;
        self
    }

    pub fn render(&self, sink: &mut RenderSink<'_>) {
        self.render_with_localized(sink);
    }

    pub(crate) fn render_with_localized(&self, sink: &mut RenderSink<'_>) -> bool {
        if self.calendar_date {
            self.render_calendar_date(sink);
            return false;
        }
        let localized = !matches!(self.tz_mode, TimeZoneMode::FixedUtc)
            && self.custom_text.is_none()
            && !self.machine.is_empty();
        let (tz_attr, effective_tz) = self.resolve_effective_tz();
        let display_text = self.resolve_display_text(&effective_tz);
        let datetime = (!self.machine.is_empty()).then_some(self.machine.as_str());
        let title = if self.tooltip.unwrap_or(localized) {
            self.timestamp
                .map(|ts| format_title_text(ts, &effective_tz))
        } else {
            None
        };
        let local_time = localized.then(|| {
            crate::sdui::bundles::push_ui_extras(sink);
            self.style.local_time_attr()
        });
        let tz = if localized { tz_attr } else { None };
        crate::view! {
            <time
                datetime=datetime
                title=title
                data-livecell-local-time=local_time
                data-livecell-tz=tz
            >{display_text}</time>
        }
        .render_to(sink);
        localized
    }

    fn render_calendar_date(&self, sink: &mut RenderSink<'_>) {
        let datetime = (!self.machine.is_empty()).then_some(self.machine.as_str());
        let business_tz = if self.calendar_business_tz {
            current_viewer_tz_name()
        } else {
            None
        };
        let text = self
            .custom_text
            .clone()
            .unwrap_or_else(|| split_date(&self.machine).to_owned());
        crate::view! {
            <time datetime=datetime data-kxed-business-tz=business_tz>{text}</time>
        }
        .render_to(sink);
    }

    fn resolve_display_text(&self, effective_tz: &TimeZone) -> String {
        if let Some(custom) = &self.custom_text {
            return custom.clone();
        }
        if matches!(self.tz_mode, TimeZoneMode::FixedUtc) {
            return match self.style {
                TimeStyle::Date => split_date(&self.machine).to_owned(),
                TimeStyle::DateTimeMillis | TimeStyle::DateTimeMinute => self
                    .timestamp
                    .map(|ts| format_wall_text(ts, &TimeZone::UTC, self.style))
                    .unwrap_or_else(|| standard_date_time(&self.machine)),
                TimeStyle::DateTime | TimeStyle::Relative => standard_date_time(&self.machine),
            };
        }
        if let Some(ts) = self.timestamp {
            format_wall_text(ts, effective_tz, self.style)
        } else if matches!(self.style, TimeStyle::Date) {
            split_date(&self.machine).to_owned()
        } else {
            standard_date_time(&self.machine)
        }
    }

    fn resolve_effective_tz(&self) -> (Option<String>, TimeZone) {
        match &self.tz_mode {
            TimeZoneMode::ViewerContext => scoped_viewer_tz()
                .map(|(iana, tz)| (Some(iana), tz))
                .unwrap_or((None, TimeZone::UTC)),
            TimeZoneMode::Explicit(raw) => raw
                .as_deref()
                .and_then(resolve_explicit_tz)
                .map(|(iana, tz)| (Some(iana), tz))
                .unwrap_or((None, TimeZone::UTC)),
            TimeZoneMode::FixedUtc => (None, TimeZone::UTC),
        }
    }
}

impl RenderSsr for TimeDisplay {
    fn render_to(&self, sink: &mut RenderSink<'_>) {
        self.render_with_localized(sink);
    }
}

/// 按当前 `ViewerTimezone::current()` 渲染 Unix 秒级时间戳。
pub fn render_timestamp(unix_secs: i64) -> TimeDisplay {
    TimeDisplay::unix_secs(unix_secs)
}

/// 按显式可选 IANA 时区渲染 Unix 秒级时间戳。
pub fn render_timestamp_in_tz(unix_secs: i64, tz: Option<&str>) -> TimeDisplay {
    TimeDisplay::unix_secs(unix_secs).time_zone(tz)
}

pub(crate) fn current_viewer_tz_name() -> Option<String> {
    #[cfg(feature = "fly")]
    {
        Some(crate::fly::panel::ViewerTimezone::current().to_string())
    }
    #[cfg(not(feature = "fly"))]
    {
        None
    }
}

pub(crate) fn parse_zoned_timestamp(raw: &str) -> Option<Timestamp> {
    let trimmed = raw.trim();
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

pub(crate) fn format_utc_iso(ts: Timestamp) -> String {
    let dt = Offset::UTC.to_datetime(ts);
    let ms = ts.subsec_nanosecond().unsigned_abs() / 1_000_000;
    let base = format_ymd_hms(dt, 'T');
    if ms == 0 {
        format!("{base}Z")
    } else {
        format!("{base}.{ms:03}Z")
    }
}

fn format_utc_iso_minute(ts: Timestamp) -> String {
    let dt = Offset::UTC.to_datetime(ts);
    let (y, mo, d, h, mi) = (dt.year(), dt.month(), dt.day(), dt.hour(), dt.minute());
    format!("{y:04}-{mo:02}-{d:02}T{h:02}:{mi:02}Z")
}

fn format_wall_text(ts: Timestamp, tz: &TimeZone, style: TimeStyle) -> String {
    let dt = tz.to_datetime(ts);
    match style {
        TimeStyle::Date => format!("{:04}-{:02}-{:02}", dt.year(), dt.month(), dt.day()),
        TimeStyle::DateTimeMinute => {
            let (y, mo, d, h, mi) = (dt.year(), dt.month(), dt.day(), dt.hour(), dt.minute());
            format!("{y:04}-{mo:02}-{d:02} {h:02}:{mi:02}")
        }
        TimeStyle::DateTimeMillis => {
            let ms = ts.subsec_nanosecond().unsigned_abs() / 1_000_000;
            format!("{}.{ms:03}", format_ymd_hms(dt, ' '))
        }
        TimeStyle::DateTime | TimeStyle::Relative => format_ymd_hms(dt, ' '),
    }
}

fn format_title_text(ts: Timestamp, tz: &TimeZone) -> String {
    let offset = tz.to_offset(ts);
    let dt = offset.to_datetime(ts);
    let total_secs = offset.seconds();
    let sign = if total_secs < 0 { '-' } else { '+' };
    let abs = total_secs.unsigned_abs();
    let (h, m) = (abs / 3600, (abs % 3600) / 60);
    format!("{} UTC{sign}{h:02}:{m:02}", format_ymd_hms(dt, ' '))
}

fn format_ymd_hms(dt: jiff::civil::DateTime, sep: char) -> String {
    let (y, mo, d) = (dt.year(), dt.month(), dt.day());
    let (h, mi, s) = (dt.hour(), dt.minute(), dt.second());
    format!("{y:04}-{mo:02}-{d:02}{sep}{h:02}:{mi:02}:{s:02}")
}

fn split_date(state: &str) -> &str {
    state.split_once(['T', ' ']).map_or(state, |(d, _)| d)
}

#[cfg(feature = "fly")]
fn scoped_viewer_tz() -> Option<(String, TimeZone)> {
    let tz = crate::fly::panel::ViewerTimezone::scoped()?;
    Some((tz.as_str().to_owned(), tz.to_jiff()))
}

#[cfg(not(feature = "fly"))]
fn scoped_viewer_tz() -> Option<(String, TimeZone)> {
    None
}

#[cfg(feature = "fly")]
fn resolve_explicit_tz(raw: &str) -> Option<(String, TimeZone)> {
    let trimmed = raw.trim();
    if trimmed.is_empty() {
        return None;
    }
    let tz = crate::fly::panel::ViewerTimezone::new(trimmed).ok()?;
    Some((tz.as_str().to_owned(), tz.to_jiff()))
}

#[cfg(not(feature = "fly"))]
fn resolve_explicit_tz(raw: &str) -> Option<(String, TimeZone)> {
    let trimmed = raw.trim();
    if trimmed.is_empty() {
        return None;
    }
    let zone = jiff::tz::TimeZoneDatabase::bundled().get(trimmed).ok()?;
    let canonical = zone.iana_name().unwrap_or(trimmed).to_owned();
    Some((canonical, zone))
}
