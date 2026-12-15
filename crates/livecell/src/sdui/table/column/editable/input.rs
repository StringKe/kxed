//! 文本输入列与数字输入列。

use super::super::builders::{column_builders, column_edit_builders};
use super::super::chrome::{Column, ColumnAlign};
use super::super::prepared::PreparedColumn;
use super::super::TableColumn;
use super::ColumnEdit;
use crate::sdui::schema::{Closure, ElementKind, IntoClosure};
use crate::sdui::{AttrBagExt, RenderSink};
use serde_json::Value;
use std::time::Duration;

const NUMBER_INPUT_CLASS: &str = "kxed-table-number-input";
const NUMBER_WRAP_CLASS: &str = "kxed-table-number-input-wrap";

/// 文本输入列。默认 500ms 静默后回传，逐字输入不会每敲一下就发一次；可改用 `commit_on_change()` 在失焦/回车时即时提交。
pub struct TextInputColumn {
    column: Column,
    edit: ColumnEdit,
    input_type: Closure<String>,
    min: Option<Closure<String>>,
    max: Option<Closure<String>>,
    step: Option<Closure<String>>,
    events: &'static str,
}

impl TextInputColumn {
    pub fn make(name: impl Into<String>) -> Self {
        let mut column = ColumnEdit::column(name);
        column.placeholder = Closure::value(String::new());
        Self {
            column,
            edit: ColumnEdit::new(Duration::from_millis(500)),
            input_type: Closure::value("text".to_string()),
            min: None,
            max: None,
            step: None,
            events: "input",
        }
    }

    pub fn input_type(mut self, input_type: impl IntoClosure<String>) -> Self {
        self.input_type = input_type.into_closure();
        self
    }

    pub fn numeric(self) -> Self {
        self.input_type("number")
    }

    pub fn min(mut self, min: impl IntoClosure<String>) -> Self {
        self.min = Some(min.into_closure());
        self
    }

    pub fn max(mut self, max: impl IntoClosure<String>) -> Self {
        self.max = Some(max.into_closure());
        self
    }

    pub fn step(mut self, step: impl IntoClosure<String>) -> Self {
        self.step = Some(step.into_closure());
        self
    }

    /// 改用 `change` 事件立即提交，适合按回车或失焦才保存的格子。
    pub fn commit_on_change(mut self) -> Self {
        self.events = "change";
        self.edit.debounce = Duration::ZERO;
        self
    }
}

impl TableColumn for TextInputColumn {
    fn column(&self) -> &Column {
        &self.column
    }

    fn cell(&self, cell: &PreparedColumn<'_>, sink: &mut RenderSink<'_>) {
        let ctx = cell.ctx();
        let mut attrs = self
            .edit
            .attributes(cell, ElementKind::TEXT_INPUT, self.events)
            .attr("type", self.input_type.get(ctx))
            .attr("value", cell.state());
        let placeholder = self.column.placeholder.get(ctx);
        if !placeholder.is_empty() {
            attrs = attrs.attr("placeholder", placeholder);
        }
        if let Some(min) = &self.min {
            attrs = attrs.attr("min", min.get(ctx));
        }
        if let Some(max) = &self.max {
            attrs = attrs.attr("max", max.get(ctx));
        }
        if let Some(step) = &self.step {
            attrs = attrs.attr("step", step.get(ctx));
        }
        if self.edit.is_disabled_in(cell) {
            attrs = attrs.bool_attr("disabled", true);
        }
        sink.render(crate::view! {
            <input ..&attrs>
        });
    }

    fn accepts_edit(&self, cell: &PreparedColumn<'_>, value: &Value) -> bool {
        (value.is_string() || value.is_number()) && !self.edit.is_disabled_in(cell)
    }

    fn inline_action(&self) -> Option<&str> {
        self.edit.inline_action.as_deref()
    }

    fn inline_procedure(&self) -> Option<&'static str> {
        self.edit.procedure
    }
}

/// 数字输入列：默认右对齐、等宽数字、`type="number"` 与失焦/回车即时提交，服务端复核有限数与边界。
pub struct NumberInputColumn {
    column: Column,
    edit: ColumnEdit,
    min: Option<f64>,
    max: Option<f64>,
    step: Option<f64>,
    integer: bool,
    events: &'static str,
}

impl NumberInputColumn {
    pub fn make(name: impl Into<String>) -> Self {
        let mut column = ColumnEdit::column(name);
        column.align = ColumnAlign::End;
        column.placeholder = Closure::value(String::new());
        column
            .extra_classes
            .push(Closure::value(NUMBER_INPUT_CLASS.to_string()));
        Self {
            column,
            edit: ColumnEdit::new(Duration::ZERO),
            min: None,
            max: None,
            step: None,
            integer: false,
            events: "change",
        }
    }

    pub fn min(mut self, min: f64) -> Self {
        self.min = Some(min);
        self
    }

    pub fn max(mut self, max: f64) -> Self {
        self.max = Some(max);
        self
    }

    pub fn step(mut self, step: f64) -> Self {
        self.step = Some(step);
        self
    }

    pub fn integer(mut self) -> Self {
        self.integer = true;
        if self.step.is_none() {
            self.step = Some(1.0);
        }
        self
    }

    pub fn commit_on_change(mut self) -> Self {
        self.events = "change";
        self.edit.debounce = Duration::ZERO;
        self
    }
}

impl TableColumn for NumberInputColumn {
    fn column(&self) -> &Column {
        &self.column
    }

    fn cell(&self, cell: &PreparedColumn<'_>, sink: &mut RenderSink<'_>) {
        let ctx = cell.ctx();
        let mut attrs = self
            .edit
            .attributes(cell, ElementKind::TEXT_INPUT, self.events)
            .class(NUMBER_INPUT_CLASS)
            .attr("type", "number")
            .attr("value", cell.state());
        let placeholder = self.column.placeholder.get(ctx);
        if !placeholder.is_empty() {
            attrs = attrs.attr("placeholder", placeholder);
        }
        if let Some(min) = self.min {
            attrs = attrs.attr("min", min.to_string());
        }
        if let Some(max) = self.max {
            attrs = attrs.attr("max", max.to_string());
        }
        match self.step {
            Some(step) => attrs = attrs.attr("step", step.to_string()),
            None if self.integer => attrs = attrs.attr("step", "1"),
            None => attrs = attrs.attr("step", "any"),
        }
        if self.edit.is_disabled_in(cell) {
            attrs = attrs.bool_attr("disabled", true);
        }
        let prefix = self
            .column
            .prefix
            .as_ref()
            .map(|p| p.get(ctx))
            .filter(|text| !text.is_empty());
        let suffix = self
            .column
            .suffix
            .as_ref()
            .map(|s| s.get(ctx))
            .filter(|text| !text.is_empty());
        if prefix.is_none() && suffix.is_none() {
            sink.render(crate::view! { <input ..&attrs> });
            return;
        }
        let affix_class = ElementKind::AFFIX.default_classes();
        sink.render(crate::view! {
            <span class={NUMBER_WRAP_CLASS}>
                @if let Some(ref prefix) = prefix {
                    <span class={affix_class}>{prefix}</span>
                }
                <input ..&attrs>
                @if let Some(ref suffix) = suffix {
                    <span class={affix_class}>{suffix}</span>
                }
            </span>
        });
    }

    fn accepts_edit(&self, cell: &PreparedColumn<'_>, value: &Value) -> bool {
        if self.edit.is_disabled_in(cell) {
            return false;
        }
        let Some(number) = parse_finite_number(value) else {
            return false;
        };
        if self.integer && number.fract() != 0.0 {
            return false;
        }
        if self.min.is_some_and(|min| number < min) {
            return false;
        }
        if self.max.is_some_and(|max| number > max) {
            return false;
        }
        true
    }

    fn inline_action(&self) -> Option<&str> {
        self.edit.inline_action.as_deref()
    }

    fn inline_procedure(&self) -> Option<&'static str> {
        self.edit.procedure
    }
}

fn parse_finite_number(value: &Value) -> Option<f64> {
    match value {
        Value::Number(number) => number.as_f64(),
        Value::String(text) => {
            let trimmed = text.trim();
            if trimmed.is_empty() {
                return None;
            }
            trimmed.parse::<f64>().ok()
        }
        _ => None,
    }
    .filter(|number| number.is_finite())
}

column_builders!(TextInputColumn);
column_builders!(NumberInputColumn);
column_edit_builders!(TextInputColumn);
column_edit_builders!(NumberInputColumn);
