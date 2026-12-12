//! 可编辑列：下拉、开关、文本输入与勾选框。四种列的控件都绑定在 `$table.<表>.$edit` 命名空间下，编辑值因此与记录分处不同顶层键，store 合并不会把整份记录冲掉。

use super::builders::{column_builders, column_edit_builders};
use super::chrome::Column;
use super::prepared::PreparedColumn;
use super::TableColumn;
use crate::sdui::fields::select_panel::simple::{SimpleOption, SimpleSelect};
use crate::sdui::schema::{Closure, ClosureCtx, ElementKind, IntoClosure};
use crate::sdui::value::is_truthy;
use crate::sdui::{AttrBag, AttrBagExt, RenderSink};
use serde_json::Value;
use std::time::Duration;

const TOGGLE_CELL: ElementKind = ElementKind::new("kxed-toggle-cell");

/// 可编辑列共用的控件状态。
#[derive(Clone)]
pub struct ColumnEdit {
    pub disabled: Closure<bool>,
    pub debounce: Duration,
}

impl ColumnEdit {
    /// `debounce` 是控件回传前的静默期：勾选类控件用 `Duration::ZERO` 立即回传，逐字输入的文本框需要一段静默期才不会每敲一下就发一次。
    pub fn new(debounce: Duration) -> Self {
        Self {
            disabled: Closure::value(false),
            debounce,
        }
    }

    /// 可编辑列的列外壳：控件不跟随整行点击行为，否则点一下会先跳走而不是进入编辑。
    fn column(name: impl Into<String>) -> Column {
        let mut column = Column::new(name, ElementKind::TABLE_CELL);
        column.record_link = false;
        column
    }

    fn attributes(
        &self,
        cell: &PreparedColumn<'_>,
        kind: ElementKind,
        events: &str,
    ) -> AttrBag {
        cell.control(kind, events, self.debounce)
    }

    fn is_disabled(&self, ctx: &ClosureCtx<'_>) -> bool {
        self.disabled.get(ctx)
    }
}

/// 下拉列的一个选项。
pub struct ColumnOption {
    value: Closure<String>,
    label: Closure<String>,
}

impl ColumnOption {
    pub fn new(value: impl IntoClosure<String>, label: impl IntoClosure<String>) -> Self {
        Self {
            value: value.into_closure(),
            label: label.into_closure(),
        }
    }
}

/// 下拉列。
pub struct SelectColumn {
    column: Column,
    edit: ColumnEdit,
    options: Vec<ColumnOption>,
    placeholder_option: Option<Closure<String>>,
}

impl SelectColumn {
    pub fn make(name: impl Into<String>) -> Self {
        Self {
            column: ColumnEdit::column(name),
            edit: ColumnEdit::new(Duration::ZERO),
            options: Vec::new(),
            placeholder_option: None,
        }
    }

    pub fn options(mut self, options: impl IntoIterator<Item = ColumnOption>) -> Self {
        self.options.extend(options);
        self
    }

    /// 空值选项的文字，选中它等于把该行这一列清空。
    pub fn empty_option(mut self, label: impl IntoClosure<String>) -> Self {
        self.placeholder_option = Some(label.into_closure());
        self
    }
}

impl TableColumn for SelectColumn {
    fn column(&self) -> &Column {
        &self.column
    }

    fn cell(&self, cell: &PreparedColumn<'_>, sink: &mut RenderSink<'_>) {
        let ctx = cell.ctx();
        let state = cell.state();
        let mut options = Vec::new();
        if let Some(label) = &self.placeholder_option {
            options.push(SimpleOption::new("", label.get(ctx)));
        }
        for option in &self.options {
            let value = option.value.get(ctx);
            let key = format!("option:{}:{value}", cell.key());
            options.push(SimpleOption::new(value, option.label.get(ctx)).with_key(key));
        }
        SimpleSelect::new(cell.column().header_label(ctx), state)
            .model(cell.field_target())
            .debounce_ms(self.edit.debounce.as_millis().to_string())
            .disabled_if(self.edit.is_disabled(ctx))
            .compact()
            .options(options)
            .render(sink);
    }

    fn accepts_edit(&self, cell: &PreparedColumn<'_>, value: &Value) -> bool {
        let Value::String(value) = value else {
            return false;
        };
        !self.edit.is_disabled(cell.ctx())
            && ((value.is_empty() && self.placeholder_option.is_some())
                || self
                    .options
                    .iter()
                    .any(|option| option.value.get(cell.ctx()) == *value))
    }
}

/// 开关列。
pub struct ToggleColumn {
    column: Column,
    edit: ColumnEdit,
}

impl ToggleColumn {
    pub fn make(name: impl Into<String>) -> Self {
        Self {
            column: ColumnEdit::column(name),
            edit: ColumnEdit::new(Duration::ZERO),
        }
    }
}

impl TableColumn for ToggleColumn {
    fn column(&self) -> &Column {
        &self.column
    }

    fn cell(&self, cell: &PreparedColumn<'_>, sink: &mut RenderSink<'_>) {
        checkbox(cell, &self.edit, ElementKind::TOGGLE, true, sink);
    }

    fn accepts_edit(&self, cell: &PreparedColumn<'_>, value: &Value) -> bool {
        value.is_boolean() && !self.edit.is_disabled(cell.ctx())
    }
}

/// 勾选框列。
pub struct CheckboxColumn {
    column: Column,
    edit: ColumnEdit,
}

impl CheckboxColumn {
    pub fn make(name: impl Into<String>) -> Self {
        Self {
            column: ColumnEdit::column(name),
            edit: ColumnEdit::new(Duration::ZERO),
        }
    }
}

impl TableColumn for CheckboxColumn {
    fn column(&self) -> &Column {
        &self.column
    }

    fn cell(&self, cell: &PreparedColumn<'_>, sink: &mut RenderSink<'_>) {
        checkbox(cell, &self.edit, ElementKind::CHECKBOX, false, sink);
    }

    fn accepts_edit(&self, cell: &PreparedColumn<'_>, value: &Value) -> bool {
        value.is_boolean() && !self.edit.is_disabled(cell.ctx())
    }
}

fn checkbox(
    cell: &PreparedColumn<'_>,
    edit: &ColumnEdit,
    kind: ElementKind,
    switch: bool,
    sink: &mut RenderSink<'_>,
) {
    let mut attrs = edit
        .attributes(cell, kind, "change")
        .attr("type", "checkbox");
    if switch {
        attrs = attrs.role("switch");
    }
    if is_truthy(cell.value()) {
        attrs = attrs.bool_attr("checked", true);
    }
    if edit.is_disabled(cell.ctx()) {
        attrs = attrs.bool_attr("disabled", true);
    }
    if !switch {
        sink.buf.push_static("<input");
        attrs.write_to(sink.buf);
        sink.buf.push_static(">");
        return;
    }
    // 轨道与滑块只靠颜色表意，旁边写出「开」或「关」；两段文案都输出，由 `:checked` 兄弟选择器留下当前一段，勾选后服务端回渲染之前文字也不会落后于滑块。
    let wrap_attrs = AttrBag::new().class(TOGGLE_CELL.default_classes());
    sink.buf.push_static("<span");
    wrap_attrs.write_to(sink.buf);
    sink.buf.push_static("><input");
    attrs.write_to(sink.buf);
    sink.buf.push_static(">");
    for (state_kind, key) in [
        (ElementKind::TOGGLE_ON, "sdui-toggle-on"),
        (ElementKind::TOGGLE_OFF, "sdui-toggle-off"),
    ] {
        let state_attrs = AttrBag::new().class(state_kind.default_classes());
        sink.buf.push_static("<span");
        state_attrs.write_to(sink.buf);
        sink.buf.push_static(">");
        sink.buf
            .push_escaped(&crate::sdui::i18n::msg(key).get(cell.ctx()));
        sink.buf.push_static("</span>");
    }
    sink.buf.push_static("</span>");
}

/// 文本输入列。默认 500ms 静默后回传，逐字输入不会每敲一下就发一次。
pub struct TextInputColumn {
    column: Column,
    edit: ColumnEdit,
    input_type: Closure<String>,
}

impl TextInputColumn {
    pub fn make(name: impl Into<String>) -> Self {
        Self {
            column: ColumnEdit::column(name),
            edit: ColumnEdit::new(Duration::from_millis(500)),
            input_type: Closure::value("text".to_string()),
        }
    }

    pub fn input_type(mut self, input_type: impl IntoClosure<String>) -> Self {
        self.input_type = input_type.into_closure();
        self
    }

    pub fn numeric(self) -> Self {
        self.input_type("number")
    }
}

impl TableColumn for TextInputColumn {
    fn column(&self) -> &Column {
        &self.column
    }

    fn cell(&self, cell: &PreparedColumn<'_>, sink: &mut RenderSink<'_>) {
        let mut attrs = self
            .edit
            .attributes(cell, ElementKind::TEXT_INPUT, "input")
            .attr("type", self.input_type.get(cell.ctx()))
            .attr("value", cell.state());
        if self.edit.is_disabled(cell.ctx()) {
            attrs = attrs.bool_attr("disabled", true);
        }
        sink.buf.push_static("<input");
        attrs.write_to(sink.buf);
        sink.buf.push_static(">");
    }

    fn accepts_edit(&self, cell: &PreparedColumn<'_>, value: &Value) -> bool {
        (value.is_string() || value.is_number()) && !self.edit.is_disabled(cell.ctx())
    }
}

column_builders!(SelectColumn);
column_builders!(ToggleColumn);
column_builders!(CheckboxColumn);
column_builders!(TextInputColumn);
column_edit_builders!(SelectColumn);
column_edit_builders!(ToggleColumn);
column_edit_builders!(CheckboxColumn);
column_edit_builders!(TextInputColumn);
