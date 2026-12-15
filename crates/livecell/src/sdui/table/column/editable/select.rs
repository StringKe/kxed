//! 下拉列，支持静态与按行动态选项，以及按当前选中值附带语义色。

use super::super::builders::{column_builders, column_edit_builders};
use super::super::chrome::Column;
use super::super::prepared::PreparedColumn;
use super::super::TableColumn;
use super::ColumnEdit;
use crate::sdui::fields::select_panel::simple::{SimpleOption, SimpleSelect};
use crate::sdui::schema::{Closure, ClosureCtx, Color, IntoClosure};
use crate::sdui::RenderSink;
use serde_json::Value;
use std::time::Duration;

/// 下拉列的一个选项。
#[derive(Clone)]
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
    options_resolver: Option<Closure<Vec<ColumnOption>>>,
    placeholder_option: Option<Closure<String>>,
    colors: Vec<(String, Color)>,
}

impl SelectColumn {
    pub fn make(name: impl Into<String>) -> Self {
        Self {
            column: ColumnEdit::column(name),
            edit: ColumnEdit::new(Duration::ZERO),
            options: Vec::new(),
            options_resolver: None,
            placeholder_option: None,
            colors: Vec::new(),
        }
    }

    pub fn options(mut self, options: impl IntoIterator<Item = ColumnOption>) -> Self {
        self.options.extend(options);
        self
    }

    /// 按行动态生成可选项；`accepts_edit` 同步按这一份动态选项复核。
    pub fn options_with(
        mut self,
        options: impl Fn(&ClosureCtx<'_>) -> Vec<ColumnOption> + Send + Sync + 'static,
    ) -> Self {
        self.options_resolver = Some(Closure::new(options));
        self
    }

    /// 空值选项的文字，选中它等于把该行这一列清空。
    pub fn empty_option(mut self, label: impl IntoClosure<String>) -> Self {
        self.placeholder_option = Some(label.into_closure());
        self
    }

    /// 当前选中值等于 `value` 时给控件附带语义色；重复登记时后者覆盖前者。
    pub fn color_for(mut self, value: impl Into<String>, color: Color) -> Self {
        let value = value.into();
        self.colors.retain(|(known, _)| known != &value);
        self.colors.push((value, color));
        self
    }

    /// 批量登记选中值到语义色的映射。
    pub fn colors<S>(mut self, colors: impl IntoIterator<Item = (S, Color)>) -> Self
    where
        S: Into<String>,
    {
        for (value, color) in colors {
            self = self.color_for(value, color);
        }
        self
    }

    fn resolved_options(&self, ctx: &ClosureCtx<'_>) -> Vec<ColumnOption> {
        let mut list = self.options.clone();
        if let Some(resolver) = &self.options_resolver {
            list.extend(resolver.get(ctx));
        }
        list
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
        for option in self.resolved_options(ctx) {
            let value = option.value.get(ctx);
            let key = format!("option:{}:{value}", cell.key());
            options.push(SimpleOption::new(value, option.label.get(ctx)).with_key(key));
        }
        let mut select = SimpleSelect::new(cell.column().header_label(ctx), state.clone())
            .model(cell.field_target())
            .debounce_ms(self.edit.debounce.as_millis().to_string())
            .disabled_if(self.edit.is_disabled_in(cell))
            .compact()
            .options(options);
        if let Some((_, color)) = self.colors.iter().find(|(value, _)| value == &state) {
            select = select.trigger_class(color.class());
        }
        select.render(sink);
    }

    fn accepts_edit(&self, cell: &PreparedColumn<'_>, value: &Value) -> bool {
        let Value::String(value) = value else {
            return false;
        };
        if self.edit.is_disabled_in(cell) {
            return false;
        }
        let ctx = cell.ctx();
        (value.is_empty() && self.placeholder_option.is_some())
            || self
                .resolved_options(ctx)
                .into_iter()
                .any(|option| option.value.get(ctx) == *value)
    }

    fn inline_action(&self) -> Option<&str> {
        self.edit.inline_action.as_deref()
    }

    fn inline_procedure(&self) -> Option<&'static str> {
        self.edit.procedure
    }
}

column_builders!(SelectColumn);
column_edit_builders!(SelectColumn);
