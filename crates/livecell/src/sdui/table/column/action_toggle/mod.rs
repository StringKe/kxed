//! 动作驱动行内开关列：按行状态裁决目标动作与权限，支持直接触发、行内 Popconfirm 确认与 Modal 弹窗。

mod render;

use super::action_binding::{
    push_unique_action, resolve_cell_action, BoundRowAction, ConfirmConfig,
};
use super::builders::column_builders;
use super::chrome::Column;
use super::decorate::column_style;
use super::prepared::PreparedColumn;
use super::TableColumn;
use crate::sdui::overlay::OverlayPlacement;
use crate::sdui::schema::{Closure, ClosureCtx, Color, ElementKind, IntoClosure};
use crate::sdui::value::is_truthy;
use crate::sdui::{Assets, AttrBagExt, RenderSink};
use render::PopconfirmView;
use serde_json::Value;

/// 动作驱动行内开关列：不改写表格 `$edit` store，点击直接执行或先确认再派发行级动作。
pub struct ActionToggleColumn {
    column: Column,
    state_resolver: Option<Closure<bool>>,
    on_value: Option<Value>,
    single_action: Option<String>,
    on_action: Option<String>,
    off_action: Option<String>,
    on_label: Option<Closure<String>>,
    off_label: Option<Closure<String>>,
    show_labels: bool,
    disabled: Closure<bool>,
    disabled_when_on: bool,
    disabled_when_off: bool,
    confirm_on: ConfirmConfig,
    confirm_off: ConfirmConfig,
    confirm_placement: OverlayPlacement,
}

impl ActionToggleColumn {
    pub fn make(name: impl Into<String>) -> Self {
        let mut column = Column::new(name, ElementKind::TABLE_CELL);
        // 动作列不跟随整行点击跳转，防止点按开关先触发行导航。
        column.record_link = false;
        column.assets = Assets::default().styles([column_style()]);
        Self {
            column,
            state_resolver: None,
            on_value: None,
            single_action: None,
            on_action: None,
            off_action: None,
            on_label: None,
            off_label: None,
            show_labels: true,
            disabled: Closure::value(false),
            disabled_when_on: false,
            disabled_when_off: false,
            confirm_on: ConfirmConfig::default(),
            confirm_off: ConfirmConfig::default(),
            confirm_placement: OverlayPlacement::Start,
        }
    }

    pub fn state_using(
        mut self,
        resolver: impl Fn(&ClosureCtx<'_>) -> bool + Send + Sync + 'static,
    ) -> Self {
        self.state_resolver = Some(Closure::new(resolver));
        self
    }

    pub fn on_value(mut self, value: impl Into<Value>) -> Self {
        self.on_value = Some(value.into());
        self
    }

    pub fn on_action(mut self, name: impl Into<String>) -> Self {
        self.on_action = Some(name.into());
        self
    }

    pub fn off_action(mut self, name: impl Into<String>) -> Self {
        self.off_action = Some(name.into());
        self
    }

    pub fn action(mut self, name: impl Into<String>) -> Self {
        self.single_action = Some(name.into());
        self
    }

    pub fn on_label(mut self, label: impl IntoClosure<String>) -> Self {
        self.on_label = Some(label.into_closure());
        self
    }

    pub fn off_label(mut self, label: impl IntoClosure<String>) -> Self {
        self.off_label = Some(label.into_closure());
        self
    }

    pub fn without_labels(mut self) -> Self {
        self.show_labels = false;
        self
    }

    pub fn disabled(mut self) -> Self {
        self.disabled = Closure::value(true);
        self
    }

    pub fn disabled_if(mut self, disabled: impl IntoClosure<bool>) -> Self {
        self.disabled = disabled.into_closure();
        self
    }

    pub fn disabled_when_on(mut self) -> Self {
        self.disabled_when_on = true;
        self
    }

    pub fn disabled_when_off(mut self) -> Self {
        self.disabled_when_off = true;
        self
    }

    pub fn confirm_on(mut self, title: impl IntoClosure<String>) -> Self {
        self.confirm_on.title = Some(title.into_closure());
        self
    }

    pub fn confirm_on_description(mut self, description: impl IntoClosure<String>) -> Self {
        self.confirm_on.description = Some(description.into_closure());
        self
    }

    pub fn confirm_on_color(mut self, color: impl IntoClosure<Color>) -> Self {
        self.confirm_on.color = Some(color.into_closure());
        self
    }

    pub fn confirm_off(mut self, title: impl IntoClosure<String>) -> Self {
        self.confirm_off.title = Some(title.into_closure());
        self
    }

    pub fn confirm_off_description(mut self, description: impl IntoClosure<String>) -> Self {
        self.confirm_off.description = Some(description.into_closure());
        self
    }

    pub fn confirm_off_color(mut self, color: impl IntoClosure<Color>) -> Self {
        self.confirm_off.color = Some(color.into_closure());
        self
    }

    pub fn confirm_placement(mut self, placement: OverlayPlacement) -> Self {
        self.confirm_placement = placement;
        self
    }

    fn current_state(&self, cell: &PreparedColumn<'_>) -> bool {
        if let Some(resolver) = &self.state_resolver {
            return resolver.get(cell.ctx());
        }
        match &self.on_value {
            Some(expected) => cell.value() == Some(expected),
            None => is_truthy(cell.value()),
        }
    }

    fn target_action(&self, current_on: bool) -> Option<&str> {
        let name = if current_on {
            self.off_action.as_deref().or(self.single_action.as_deref())
        } else {
            self.on_action.as_deref().or(self.single_action.as_deref())
        };
        name.filter(|s| !s.is_empty())
    }
}

impl TableColumn for ActionToggleColumn {
    fn column(&self) -> &Column {
        &self.column
    }

    fn claimed_actions(&self) -> Vec<String> {
        let mut names = Vec::new();
        for name in [&self.single_action, &self.on_action, &self.off_action]
            .into_iter()
            .flatten()
        {
            push_unique_action(&mut names, name);
        }
        names
    }

    fn cell(&self, cell: &PreparedColumn<'_>, sink: &mut RenderSink<'_>) {
        let ctx = cell.ctx();
        let current_on = self.current_state(cell);
        let action_name = self.target_action(current_on);
        let unique_key = format!(
            "action-toggle:{}:{}:{}",
            cell.column().name,
            action_name.unwrap_or(""),
            cell.key()
        );
        let blocked = self.disabled.get(ctx)
            || (current_on && self.disabled_when_on)
            || (!current_on && self.disabled_when_off);
        let resolved = (!blocked)
            .then_some(action_name)
            .flatten()
            .and_then(|action| {
                resolve_cell_action(action, cell, vec![Value::String(cell.key().to_string())])
            });
        let Some(bound) = resolved else {
            let attrs = self
                .switch_attrs(cell, current_on)
                .bool_attr("disabled", true)
                .aria("disabled", "true");
            self.render_wrapped_switch(cell, current_on, &unique_key, attrs, sink);
            return;
        };
        let unique_key = format!(
            "action-toggle:{}:{}:{}",
            cell.column().name,
            bound.action_name(),
            cell.key()
        );
        let confirm = if current_on {
            &self.confirm_off
        } else {
            &self.confirm_on
        };
        let (col_title, col_desc, col_color) = confirm.resolve(ctx);
        match bound {
            bound @ BoundRowAction::ModalTrigger { .. } => {
                self.render_modal(cell, current_on, &unique_key, bound, sink);
            }
            BoundRowAction::Popconfirm {
                action,
                arguments,
                metadata,
                title,
                description,
                confirm_label,
                cancel_label,
                confirm_color,
                placement,
                ..
            } => {
                self.render_popconfirm(
                    cell,
                    current_on,
                    &unique_key,
                    PopconfirmView {
                        action,
                        arguments,
                        metadata,
                        title: col_title.unwrap_or(title),
                        description: col_desc.or(description),
                        confirm_label,
                        cancel_label,
                        confirm_color: col_color.unwrap_or(confirm_color),
                        placement: if confirm.has_title() {
                            self.confirm_placement
                        } else {
                            placement
                        },
                    },
                    sink,
                );
            }
            BoundRowAction::Direct {
                action,
                arguments,
                metadata,
                ..
            } => {
                if let Some(title) = col_title {
                    self.render_popconfirm(
                        cell,
                        current_on,
                        &unique_key,
                        PopconfirmView {
                            action,
                            arguments,
                            metadata,
                            title,
                            description: col_desc,
                            confirm_label: None,
                            cancel_label: None,
                            confirm_color: col_color.unwrap_or(Color::Danger),
                            placement: self.confirm_placement,
                        },
                        sink,
                    );
                    return;
                }
                let mut attrs = self
                    .switch_attrs(cell, current_on)
                    .data("livecell-click", action)
                    .data(
                        "livecell-params",
                        serde_json::to_string(&arguments).unwrap_or_else(|_| "[]".to_string()),
                    );
                if metadata.as_object().is_some_and(|m| !m.is_empty()) {
                    attrs = attrs.data(
                        "livecell-metadata",
                        serde_json::to_string(&metadata).unwrap_or_default(),
                    );
                }
                self.render_wrapped_switch(cell, current_on, &unique_key, attrs, sink);
            }
        }
    }
}

column_builders!(ActionToggleColumn);
