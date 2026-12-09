//! `DateColumn` 与 `DateEntry` 共享的日期时间解析、Unix 时间戳识别与 `<time>` 渲染辅助。

use crate::sdui::value::standard_date_time;
use crate::sdui::{Html, HtmlTime, ToHtml};
use jiff::tz::Offset;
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

/// 从带时区的 ISO 8601 串计算 hover `title` 展示的完整 UTC 原值（`YYYY-MM-DD HH:mm:ss UTC`）。
pub(crate) fn utc_title_text(machine: &str) -> Option<String> {
    let trimmed = machine.trim();
    if trimmed.is_empty() {
        return None;
    }
    let normalized = if trimmed.contains(' ') && !trimmed.contains('T') {
        trimmed.replacen(' ', "T", 1)
    } else {
        trimmed.to_owned()
    };
    let ts = normalized.parse::<Timestamp>().ok()?;
    let dt = Offset::UTC.to_datetime(ts);
    Some(format!(
        "{:04}-{:02}-{:02} {:02}:{:02}:{:02} UTC",
        dt.year(),
        dt.month(),
        dt.day(),
        dt.hour(),
        dt.minute(),
        dt.second()
    ))
}

#[cfg(feature = "fly")]
pub(crate) fn current_viewer_tz() -> Option<String> {
    let tz = crate::fly::panel::ViewerTimezone::current();
    let iana = tz.as_str();
    (!iana.is_empty()).then(|| iana.to_owned())
}

#[cfg(not(feature = "fly"))]
pub(crate) fn current_viewer_tz() -> Option<String> {
    None
}

/// `<time>` 元素渲染参数，由 `DateColumn` 与 `DateEntry` 共同构造。
pub(crate) struct TimeRenderSpec<'a> {
    pub(crate) machine: &'a str,
    pub(crate) display_text: &'a str,
    pub(crate) custom_text: bool,
    pub(crate) date_only: bool,
    pub(crate) calendar_date: bool,
    pub(crate) viewer_time_zone: bool,
    pub(crate) relative: bool,
    pub(crate) with_millis: bool,
    pub(crate) utc_tooltip: Option<bool>,
}

/// 构造 `<time>` 元素并按配置附加 `data-livecell-local-time`、`data-livecell-tz` 与 hover `title`。
pub(crate) fn build_time_element(spec: &TimeRenderSpec<'_>) -> (Html, bool) {
    if spec.calendar_date {
        // 业务日历日严禁输出 data-livecell-local-time / data-livecell-tz，避免负偏移时区倒退一天。
        let mut element = HtmlTime::new();
        if !spec.machine.is_empty() {
            element = element.datetime(spec.machine);
        }
        if spec.viewer_time_zone {
            if let Some(tz) = current_viewer_tz() {
                element = element.data("kxed-business-tz", tz);
            }
        }
        return (
            element.child(Html::text(spec.display_text)).to_html(),
            false,
        );
    }
    let localized =
        (spec.viewer_time_zone || spec.relative) && !spec.custom_text && !spec.machine.is_empty();
    let show_title = spec.utc_tooltip.unwrap_or(localized);
    let mut element = HtmlTime::new();
    if !spec.machine.is_empty() {
        element = element.datetime(spec.machine);
    }
    if show_title {
        if let Some(title) = utc_title_text(spec.machine) {
            element = element.title(title);
        }
    }
    if localized {
        let style = if spec.relative {
            "relative"
        } else if spec.date_only {
            "date"
        } else if spec.with_millis {
            "datetime-ms"
        } else {
            "datetime"
        };
        element = element.data("livecell-local-time", style);
        if let Some(tz) = current_viewer_tz() {
            element = element.data("livecell-tz", tz);
        }
    }
    (
        element.child(Html::text(spec.display_text)).to_html(),
        localized,
    )
}

/// 按 `date_only` 规则生成默认人读文本（无自定义闭包时）。
pub(crate) fn default_display_text(normalized: &str, date_only: bool) -> String {
    if date_only {
        split_date(normalized).to_owned()
    } else {
        standard_date_time(normalized)
    }
}

/// 带毫秒的默认人读文本（`YYYY-MM-DD HH:mm:ss.SSS`），供审计日志等高频事件精确区分同一秒内的先后顺序。
pub(crate) fn default_display_text_with_millis(normalized: &str) -> String {
    let trimmed = normalized.trim();
    let candidate = if trimmed.contains(' ') && !trimmed.contains('T') {
        trimmed.replacen(' ', "T", 1)
    } else {
        trimmed.to_owned()
    };
    if let Ok(ts) = candidate.parse::<Timestamp>() {
        let dt = Offset::UTC.to_datetime(ts);
        let ms = ts.subsec_nanosecond().unsigned_abs() / 1_000_000;
        return format!(
            "{:04}-{:02}-{:02} {:02}:{:02}:{:02}.{:03}",
            dt.year(),
            dt.month(),
            dt.day(),
            dt.hour(),
            dt.minute(),
            dt.second(),
            ms
        );
    }
    standard_date_time(normalized)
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
    let dt = Offset::UTC.to_datetime(ts);
    let ms = ts.subsec_nanosecond() / 1_000_000;
    if ms == 0 {
        Some(format!(
            "{:04}-{:02}-{:02}T{:02}:{:02}:{:02}Z",
            dt.year(),
            dt.month(),
            dt.day(),
            dt.hour(),
            dt.minute(),
            dt.second()
        ))
    } else {
        Some(format!(
            "{:04}-{:02}-{:02}T{:02}:{:02}:{:02}.{:03}Z",
            dt.year(),
            dt.month(),
            dt.day(),
            dt.hour(),
            dt.minute(),
            dt.second(),
            ms.unsigned_abs()
        ))
    }
}

fn is_signed_digits(s: &str) -> bool {
    let digits = s.strip_prefix(['-', '+']).unwrap_or(s);
    !digits.is_empty() && digits.bytes().all(|b| b.is_ascii_digit())
}

fn is_auto_unix_string(s: &str) -> bool {
    let digits = s.strip_prefix(['-', '+']).unwrap_or(s);
    digits.len() >= 9 && digits.bytes().all(|b| b.is_ascii_digit())
}
