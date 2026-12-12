//! `DateColumn` 与 `DateEntry` 共享的日期时间解析、Unix 时间戳识别与统一 `TimeDisplay` 委托。

use crate::sdui::time::{format_utc_iso, TimeDisplay, TimeStyle};
use crate::sdui::RenderSink;
use jiff::Timestamp;
use serde_json::Value;

/// Unix 整数时间戳自动判定毫秒的绝对值阈值（`1e11`：秒对应公元 5138 年，毫秒对应 1973-03-03）。
const AUTO_MILLIS_THRESHOLD: u64 = 100_000_000_000;

/// Unix 整数时间戳精度模式，供 `DateColumn` 与 `DateEntry` 共享。
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub enum TimestampUnit {
    /// 自动区分秒与毫秒：绝对值 `>= 100_000_000_000` 按毫秒，否则按秒。
    #[default]
    Auto,
    /// 强制按 Unix 秒解析。
    Seconds,
    /// 强制按 Unix 毫秒解析。
    Milliseconds,
}

/// 日期列在服务端导出（CSV/XLSX）与展示中的语义分类：严格区分瞬时时刻与纯日历日。
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum TemporalColumnKind {
    /// 瞬时时刻（UTC 存储，导出时按 `ViewerTimezone` 格式化并在表头标注时区）。
    Instant {
        date_only: bool,
        unit: TimestampUnit,
    },
    /// 业务日历日（纯 `YYYY-MM-DD`，导出与展示均严禁时区换算）。
    CalendarDate,
}

/// 将记录取值归一化为 ISO 8601 字符串：兼容 Unix 秒/毫秒整数时间戳与既有 ISO 字符串。
pub(crate) fn normalize_temporal_value(
    value: Option<&Value>,
    fallback_state: &str,
    unit: TimestampUnit,
) -> String {
    match value {
        Some(Value::Number(num)) => num
            .as_i64()
            .and_then(|n| unix_to_utc_iso(n, unit))
            .unwrap_or_else(|| fallback_state.to_owned()),
        Some(Value::String(text)) => {
            let trimmed = text.trim();
            let should_parse = match unit {
                TimestampUnit::Auto => is_auto_unix_string(trimmed),
                TimestampUnit::Seconds | TimestampUnit::Milliseconds => is_signed_digits(trimmed),
            };
            if should_parse {
                if let Ok(n) = trimmed.parse::<i64>() {
                    if let Some(iso) = unix_to_utc_iso(n, unit) {
                        return iso;
                    }
                }
            }
            text.clone()
        }
        _ => fallback_state.to_owned(),
    }
}

/// ISO 8601 的日期与时间以 `T` 或空格分隔，提取纯日期部分。
pub(crate) fn split_date(state: &str) -> &str {
    match state.split_once(['T', ' ']) {
        Some((date, _)) => date,
        None => state,
    }
}

/// `<time>` 元素渲染参数，由 `DateColumn` 与 `DateEntry` 共同构造。
pub(crate) struct TimeRenderSpec<'a> {
    pub(crate) machine: &'a str,
    pub(crate) custom_text: Option<&'a str>,
    pub(crate) date_only: bool,
    pub(crate) calendar_date: bool,
    pub(crate) viewer_time_zone: bool,
    pub(crate) relative: bool,
    pub(crate) with_millis: bool,
    pub(crate) utc_tooltip: Option<bool>,
}

/// 委托统一 [`TimeDisplay`] 构造 `<time>` 元素，保证正文、悬停 `title` 与前端属性全仓一致。
pub(crate) fn build_time_element(spec: &TimeRenderSpec<'_>, sink: &mut RenderSink<'_>) -> bool {
    let mut display = TimeDisplay::iso(spec.machine);
    if spec.calendar_date {
        display = display.calendar_date();
        if spec.viewer_time_zone {
            display = display.with_business_tz_annotation();
        }
        if let Some(text) = spec.custom_text {
            display = display.custom_text(text);
        }
        return display.render_with_localized(sink);
    }
    let style = if spec.relative {
        TimeStyle::Relative
    } else if spec.date_only {
        TimeStyle::Date
    } else if spec.with_millis {
        TimeStyle::DateTimeMillis
    } else {
        TimeStyle::DateTime
    };
    display = display.style(style);
    if !spec.viewer_time_zone && !spec.relative {
        display = display.utc();
    }
    match spec.utc_tooltip {
        Some(true) => display = display.with_tooltip(),
        Some(false) => display = display.without_tooltip(),
        None => {}
    }
    if let Some(text) = spec.custom_text {
        display = display.custom_text(text);
    }
    display.render_with_localized(sink)
}

fn unix_to_utc_iso(n: i64, unit: TimestampUnit) -> Option<String> {
    let ts = match unit {
        TimestampUnit::Auto => {
            if n.unsigned_abs() >= AUTO_MILLIS_THRESHOLD {
                Timestamp::from_millisecond(n).ok()?
            } else {
                Timestamp::from_second(n).ok()?
            }
        }
        TimestampUnit::Seconds => Timestamp::from_second(n).ok()?,
        TimestampUnit::Milliseconds => Timestamp::from_millisecond(n).ok()?,
    };
    Some(format_utc_iso(ts))
}

fn is_signed_digits(s: &str) -> bool {
    let digits = s.strip_prefix(['-', '+']).unwrap_or(s);
    !digits.is_empty() && digits.bytes().all(|b| b.is_ascii_digit())
}

fn is_auto_unix_string(s: &str) -> bool {
    let digits = s.strip_prefix(['-', '+']).unwrap_or(s);
    digits.len() >= 9 && digits.bytes().all(|b| b.is_ascii_digit())
}
