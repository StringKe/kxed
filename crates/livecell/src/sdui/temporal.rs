//! `DateColumn` 与 `DateEntry` 共享的日期时间解析、Unix 时间戳识别与统一 `TimeDisplay` 委托。

use crate::sdui::schema::{Closure, ClosureCtx};
use crate::sdui::time::{format_utc_iso, TimeDisplay, TimeStyle};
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
pub(super) struct DateFormat {
    pub(super) datetime: Option<Closure<String>>,
    pub(super) date_only: bool,
    pub(super) calendar_date: bool,
    pub(super) viewer_time_zone: bool,
    pub(super) relative: bool,
    pub(super) with_millis: bool,
    pub(super) utc_tooltip: Option<bool>,
    pub(super) timestamp_unit: TimestampUnit,
}

impl Default for DateFormat {
    fn default() -> Self {
        Self {
            datetime: None,
            date_only: false,
            calendar_date: false,
            viewer_time_zone: true,
            relative: false,
            with_millis: false,
            utc_tooltip: None,
            timestamp_unit: TimestampUnit::Auto,
        }
    }
}

impl DateFormat {
    /// 委托统一 [`TimeDisplay`] 构造 `<time>` 元素，保证正文、悬停 `title` 与前端属性全仓一致。
    pub(super) fn display(
        &self,
        ctx: &ClosureCtx<'_>,
        value: Option<&Value>,
        state: &str,
        custom_text: Option<String>,
    ) -> TimeDisplay {
        let machine = match &self.datetime {
            Some(datetime) => datetime.get(ctx),
            None if self.calendar_date => split_date(state).to_owned(),
            None => normalize_temporal_value(value, state, self.timestamp_unit),
        };
        let mut display = TimeDisplay::iso(machine);
        if let Some(text) = custom_text {
            display = display.custom_text(text);
        }
        if self.calendar_date {
            display = display.calendar_date();
            if self.viewer_time_zone {
                display = display.with_business_tz_annotation();
            }
            return display;
        }
        let style = if self.relative {
            TimeStyle::Relative
        } else if self.date_only {
            TimeStyle::Date
        } else if self.with_millis {
            TimeStyle::DateTimeMillis
        } else {
            TimeStyle::DateTime
        };
        display = display.style(style);
        if !self.viewer_time_zone && !self.relative {
            display = display.utc();
        }
        match self.utc_tooltip {
            Some(true) => display.with_tooltip(),
            Some(false) => display.without_tooltip(),
            None => display,
        }
    }
}

macro_rules! date_format_builders {
    () => {
        /// 按查看者/业务时区显示（瞬时时刻默认开启）：正文按当前时区渲染且不带偏移，悬停 `title` 显示业务时间与时区偏移（如 `UTC+04:00`），浏览器 runtime 按 `data-livecell-tz` 或本地时区同步。
        pub fn viewer_time_zone(mut self) -> Self {
            self.format.viewer_time_zone = true;
            self
        }

        /// 显式关闭查看者/业务时区换算，固定按 UTC 输出。
        pub fn utc(self) -> Self {
            self.without_viewer_time_zone()
        }

        /// 显式关闭查看者/业务时区换算，固定按 UTC 输出。
        pub fn without_viewer_time_zone(mut self) -> Self {
            self.format.viewer_time_zone = false;
            self
        }

        /// 保留毫秒显示（`YYYY-MM-DD HH:mm:ss.SSS`），供审计日志等高频事件精确区分同一秒内的先后顺序。
        pub fn with_millis(mut self) -> Self {
            self.format.with_millis = true;
            self
        }

        /// 显式在 `<time>` 上输出悬停 `title="YYYY-MM-DD HH:mm:ss UTC±HH:MM"`。
        pub fn utc_tooltip(mut self) -> Self {
            self.format.utc_tooltip = Some(true);
            self
        }

        /// 关闭 `<time>` 上的 hover UTC `title` 提示。
        pub fn without_utc_tooltip(mut self) -> Self {
            self.format.utc_tooltip = Some(false);
            self
        }

        /// 显式按 Unix 秒解析整数时间戳。
        pub fn unix_secs(self) -> Self {
            self.timestamp_unit(TimestampUnit::Seconds)
        }

        /// 显式按 Unix 毫秒解析整数时间戳。
        pub fn unix_ms(self) -> Self {
            self.timestamp_unit(TimestampUnit::Milliseconds)
        }

        /// 业务日历日模式（如账单日/日结单）：纯 `YYYY-MM-DD`，严禁输出 `data-livecell-tz` 触发前端换算；可与 `viewer_time_zone()` 联用仅作口径标注。
        pub fn calendar_date(mut self) -> Self {
            self.format.calendar_date = true;
            self
        }
    };
}
pub(super) use date_format_builders;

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
