//! 日期详情条目：与 `DateColumn` 行为及 API 完全对齐，支持业务时区、相对时间、hover UTC 原值与 Unix 秒/毫秒时间戳。

use super::InfolistEntry;
use super::builders::entry_builders;
use super::chrome::{Entry, PreparedEntry};
use crate::sdui::schema::{Closure, ElementKind, IntoClosure};
use crate::sdui::temporal::{DateFormat, TimestampUnit, date_format_builders};
use crate::sdui::{RenderSink, RenderSsr};

/// 日期详情条目（Infolist）。支持 ISO 8601 与 Unix 秒/毫秒时间戳，与 `DateColumn` 共享时区与相对时间语义。
pub struct DateEntry {
    entry: Entry,
    text: Option<Closure<String>>,
    format: DateFormat,
    prefix: Option<Closure<String>>,
    suffix: Option<Closure<String>>,
}

impl DateEntry {
    pub fn make(name: impl Into<String>) -> Self {
        Self {
            entry: Entry::new(name, ElementKind::INFOLIST_ENTRY_VALUE),
            text: None,
            format: DateFormat::default(),
            prefix: None,
            suffix: None,
        }
    }

    date_format_builders!();

    /// 显示相对时间并在 hover `title` 保留完整 UTC 原值；无 JS 时降级显示 UTC 文本。
    pub fn relative(mut self) -> Self {
        self.format.relative = true;
        self
    }

    /// 设置 Unix 整数时间戳解析精度（默认 `TimestampUnit::Auto`）。
    pub fn timestamp_unit(mut self, unit: TimestampUnit) -> Self {
        self.format.timestamp_unit = unit;
        self
    }

    /// 自定义人读文本；声明后跳过浏览器时区改写。
    pub fn format_state_using(mut self, text: impl IntoClosure<String>) -> Self {
        self.text = Some(text.into_closure());
        self
    }

    /// `datetime` 属性的机器读值，默认是归一化后的 ISO 原文。
    pub fn datetime(mut self, datetime: impl IntoClosure<String>) -> Self {
        self.format.datetime = Some(datetime.into_closure());
        self
    }

    /// 只显示日期部分（`YYYY-MM-DD`），`datetime` 属性保留完整时刻。
    pub fn date_only(mut self) -> Self {
        self.format.date_only = true;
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

    fn value(&self, prepared: &PreparedEntry<'_>, sink: &mut RenderSink<'_>) {
        let raw_state = prepared.state();
        if raw_state.is_empty() && self.text.is_none() {
            prepared.placeholder(sink);
            return;
        }
        let resolved = prepared.resolved();
        let custom_text = self.text.as_ref().map(|text| text.get(prepared.ctx()));
        if custom_text.as_deref().is_some_and(str::is_empty) {
            prepared.placeholder(sink);
            return;
        }
        let display =
            self.format
                .display(prepared.ctx(), resolved.as_deref(), &raw_state, custom_text);
        if let Some(prefix) = &self.prefix {
            sink.buf.push_escaped(&prefix.get(prepared.ctx()));
        }
        display.render_to(sink);
        if let Some(suffix) = &self.suffix {
            sink.buf.push_escaped(&suffix.get(prepared.ctx()));
        }
    }
}

entry_builders!(DateEntry);
