//! `OperationAction<I>` 的 UI、弹窗、确认、显隐与表单配置代理方法。

use super::operation::OperationAction;
use crate::sdui::{
    Action, ClosureCtx, Color, Dehydrator, IntoClosure, IntoSchema, OverlayPlacement, Popconfirm,
    Text, ToggleAction, Validator,
};
use serde_json::Value;
use std::fmt::Display;
use std::str::FromStr;

impl<I> OperationAction<I>
where
    I: Clone + Send + Sync + Display + FromStr + 'static,
{
    #[must_use]
    pub fn configure(mut self, configure: impl FnOnce(Action) -> Action) -> Self {
        self.action = self.action.configure(configure);
        self
    }

    #[must_use]
    pub fn popconfirm(mut self, title: impl IntoClosure<String>) -> Self {
        self.action = self.action.popconfirm(title);
        self
    }

    #[must_use]
    pub fn popconfirm_with(mut self, popconfirm: Popconfirm) -> Self {
        self.action = self.action.popconfirm_with(popconfirm);
        self
    }

    #[must_use]
    pub fn confirm_description(mut self, description: impl IntoClosure<String>) -> Self {
        self.action = self.action.confirm_description(description);
        self
    }

    #[must_use]
    pub fn confirm_color(mut self, color: impl IntoClosure<Color>) -> Self {
        self.action = self.action.confirm_color(color);
        self
    }

    #[must_use]
    pub fn confirm_placement(mut self, placement: OverlayPlacement) -> Self {
        self.action = self.action.confirm_placement(placement);
        self
    }

    #[must_use]
    pub fn confirm_label(mut self, label: impl IntoClosure<String>) -> Self {
        self.action = self.action.confirm_label(label);
        self
    }

    #[must_use]
    pub fn cancel_label(mut self, label: impl IntoClosure<String>) -> Self {
        self.action = self.action.cancel_label(label);
        self
    }

    #[must_use]
    pub fn toggle(mut self, field: impl Into<String>) -> Self {
        self.action = self.action.toggle(field);
        self
    }

    #[must_use]
    pub fn configure_toggle(
        mut self,
        configure: impl FnOnce(ToggleAction) -> ToggleAction,
    ) -> Self {
        self.action = self.action.configure_toggle(configure);
        self
    }

    #[must_use]
    pub fn value_field(mut self, field: impl Into<String>) -> Self {
        self.action = self.action.value_field(field);
        self
    }

    #[must_use]
    pub fn quick_edit(mut self, fields: impl IntoSchema) -> Self {
        self.action = self.action.quick_edit(fields);
        self
    }

    #[must_use]
    pub fn bulk_set(mut self, field: impl Into<String>, value: impl Into<Value>) -> Self {
        self.action = self.action.bulk_set(field, value);
        self
    }

    #[must_use]
    pub fn also_bulk(mut self) -> Self {
        self.action = self.action.also_bulk();
        self
    }

    #[must_use]
    pub fn column_only(mut self) -> Self {
        self.action = self.action.column_only();
        self
    }

    #[must_use]
    pub fn in_toolbar(mut self) -> Self {
        self.action = self.action.in_toolbar();
        self
    }

    #[must_use]
    pub fn in_more_menu(mut self) -> Self {
        self.action = self.action.in_more_menu();
        self
    }

    #[must_use]
    pub fn in_detail_section(mut self, key: impl Into<String>) -> Self {
        self.action = self.action.in_detail_section(key);
        self
    }

    #[must_use]
    pub fn also_in_row_actions(mut self) -> Self {
        self.action = self.action.also_in_row_actions();
        self
    }

    #[must_use]
    pub fn visible_if(
        mut self,
        predicate: impl Fn(&ClosureCtx<'_>) -> bool + Send + Sync + 'static,
    ) -> Self {
        self.action = self.action.visible_if(predicate);
        self
    }

    #[must_use]
    pub fn hidden_if(
        mut self,
        predicate: impl Fn(&ClosureCtx<'_>) -> bool + Send + Sync + 'static,
    ) -> Self {
        self.action = self.action.hidden_if(predicate);
        self
    }

    #[must_use]
    pub fn when_field_eq(mut self, field: impl Into<String>, value: impl Into<Value>) -> Self {
        self.action = self.action.when_field_eq(field, value);
        self
    }

    #[must_use]
    pub fn when_field_in<V, It>(mut self, field: impl Into<String>, values: It) -> Self
    where
        It: IntoIterator<Item = V>,
        V: Into<Value>,
    {
        self.action = self.action.when_field_in(field, values);
        self
    }

    #[must_use]
    pub fn validator(mut self, validator: Validator) -> Self {
        self.action = self.action.validator(validator);
        self
    }

    #[must_use]
    pub fn dehydrator(mut self, dehydrator: Dehydrator) -> Self {
        self.action = self.action.dehydrator(dehydrator);
        self
    }

    #[must_use]
    pub fn success_notification(mut self, text: impl Into<Text>) -> Self {
        self.action = self.action.success_notification(text);
        self
    }

    #[must_use]
    pub fn success_notification_with(
        mut self,
        text: impl Fn(&ClosureCtx<'_>) -> String + Send + Sync + 'static,
    ) -> Self {
        self.action = self.action.success_notification_with(text);
        self
    }

    #[must_use]
    pub fn preview_submit_label(mut self, label: impl IntoClosure<String>) -> Self {
        self.action = self.action.preview_submit_label(label);
        self
    }

    #[must_use]
    pub fn preview_confirm_label(mut self, label: impl IntoClosure<String>) -> Self {
        self.action = self.action.preview_confirm_label(label);
        self
    }
}
