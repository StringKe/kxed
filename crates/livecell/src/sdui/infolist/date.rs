//! 日期详情条目：与 `DateColumn` 行为及 API 完全对齐，支持业务时区、相对时间、hover UTC 原值与 Unix 秒/毫秒时间戳。

use super::builders::entry_builders;
use super::chrome::{Entry, PreparedEntry};
use super::InfolistEntry;
use crate::sdui::schema::{Closure, ElementKind, IntoClosure};
use crate::sdui::temporal::{
    build_time_element, default_display_text, default_display_text_with_millis,
    normalize_temporal_value, split_date, TimeRenderSpec, TimestampUnit,
};
use crate::sdui::Html;

/// 日期详情条目（Infolist）。支持 ISO 8601 与 Unix 秒/毫秒时间戳，与 `DateColumn` 共享时区与相对时间语义。
pub struct DateEntry {
    entry: Entry,
    text: Option<Closure<String>>,
    datetime: Option<Closure<String>>,
    prefix: Option<Closure<String>>,
    suffix: Option<Closure<String>>,
    date_only: bool,
    calendar_date: bool,
    viewer_time_zone: bool,
    relative: bool,
    with_millis: bool,
    utc_tooltip: Option<bool>,
    timestamp_unit: TimestampUnit,
}

impl DateEntry {
    pub fn make(name: impl Into<String>) -> Self {
        Self {
            entry: Entry::new(name, ElementKind::INFOLIST_ENTRY_VALUE),
            text: None,
            datetime: None,
            prefix: None,
            suffix: None,
            date_only: false,
            calendar_date: false,
            viewer_time_zone: true,
            relative: false,
            with_millis: false,
            utc_tooltip: None,
            timestamp_unit: TimestampUnit::Auto,
        }
    }

    /// 按查看者/业务时区显示（瞬时时刻默认开启）：服务端写 UTC 文本与 hover `title`，浏览器 runtime 按 `data-livecell-tz` 或本地时区改写。
    pub fn viewer_time_zone(mut self) -> Self {
        self.viewer_time_zone = true;
        self
    }

    /// 显式关闭查看者/业务时区换算，固定按 UTC 输出。
    pub fn utc(self) -> Self {
        self.without_viewer_time_zone()
    }

    /// 显式关闭查看者/业务时区换算，固定按 UTC 输出。
    pub fn without_viewer_time_zone(mut self) -> Self {
        self.viewer_time_zone = false;
        self
    }

    /// 保留毫秒显示（`YYYY-MM-DD HH:mm:ss.SSS`），供审计日志等高频事件精确区分同一秒内的先后顺序。
    pub fn with_millis(mut self) -> Self {
        self.with_millis = true;
        self
    }

    /// 显示相对时间并在 hover `title` 保留完整 UTC 原值；无 JS 时降级显示 UTC 文本。
    pub fn relative(mut self) -> Self {
        self.relative = true;
        self
    }

    /// 显式在 `<time>` 上输出 hover `title="YYYY-MM-DD HH:mm:ss UTC"`。
    pub fn utc_tooltip(mut self) -> Self {
        self.utc_tooltip = Some(true);
        self
    }

    /// 关闭 `<time>` 上的 hover UTC `title` 提示。
    pub fn without_utc_tooltip(mut self) -> Self {
        self.utc_tooltip = Some(false);
        self
    }

    /// 设置 Unix 整数时间戳解析精度（默认 `TimestampUnit::Auto`）。
    pub fn timestamp_unit(mut self, unit: TimestampUnit) -> Self {
        self.timestamp_unit = unit;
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

    /// 自定义人读文本；声明后跳过浏览器时区改写。
    pub fn format_state_using(mut self, text: impl IntoClosure<String>) -> Self {
        self.text = Some(text.into_closure());
        self
    }

    /// `datetime` 属性的机器读值，默认是归一化后的 ISO 原文。
    pub fn datetime(mut self, datetime: impl IntoClosure<String>) -> Self {
        self.datetime = Some(datetime.into_closure());
        self
    }

    /// 只显示日期部分（`YYYY-MM-DD`），`datetime` 属性保留完整时刻。
    pub fn date_only(mut self) -> Self {
        self.date_only = true;
        self
    }

    /// 业务日历日模式（如账单日/日结单）：纯 `YYYY-MM-DD`，严禁输出 `data-livecell-tz` 触发前端换算；可与 `viewer_time_zone()` 联用仅作口径标注。
    pub fn calendar_date(mut self) -> Self {
        self.calendar_date = true;
        self
    }

    pub fn prefix(mut self, prefix: impl IntoClosure<String>) -> Self {
        self.prefix = Some(prefix.into_closure());
        self
    }

    pub fn suffix(mut self, suffix: impl IntoClosure<String>) -> Self {
        self.suffix = Some(suffix.into_closure());
        self
    }
}

impl InfolistEntry for DateEntry {
    fn entry(&self) -> &Entry {
        &self.entry
    }

    fn value(&self, prepared: &PreparedEntry<'_>) -> Html {
        let raw_state = prepared.state();
        if raw_state.is_empty() && self.text.is_none() {
            return prepared.placeholder();
        }
        let resolved = prepared.resolved();
        let normalized = if self.calendar_date {
            split_date(&raw_state).to_owned()
        } else {
            normalize_temporal_value(resolved.as_deref(), &raw_state, self.timestamp_unit)
        };
        let display_text = match &self.text {
            Some(text) => text.get(prepared.ctx()),
            None if self.calendar_date => normalized.clone(),
            None if self.with_millis && !self.date_only => {
                default_display_text_with_millis(&normalized)
            }
            None => default_display_text(&normalized, self.date_only),
        };
        if display_text.is_empty() {
            return prepared.placeholder();
        }
        let machine = match &self.datetime {
            Some(datetime) => datetime.get(prepared.ctx()),
            None => normalized,
        };
        let (time, _localized) = build_time_element(&TimeRenderSpec {
            machine: &machine,
            display_text: &display_text,
            custom_text: self.text.is_some(),
            date_only: self.date_only,
            calendar_date: self.calendar_date,
            viewer_time_zone: self.viewer_time_zone,
            relative: self.relative,
            with_millis: self.with_millis,
            utc_tooltip: self.utc_tooltip,
        });
        let affix = |slot: &Option<Closure<String>>| {
            slot.as_ref()
                .map(|text| Html::text(&text.get(prepared.ctx())))
        };
        let parts = affix(&self.prefix)
            .into_iter()
            .chain([time])
            .chain(affix(&self.suffix));
        Html::fragment(parts)
    }
}

entry_builders!(DateEntry);
