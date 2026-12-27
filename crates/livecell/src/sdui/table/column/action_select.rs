//! 动作驱动行内选择列：以紧凑着色徽章触发器展开行动作菜单，过滤当前值与无权选项，无可用项或禁用时降级为只读徽章。

use super::TableColumn;
use super::action_binding::{
    BoundRowAction, ConfirmConfig, PopconfirmMenuSpec, popconfirm_menu_item, push_unique_action,
    resolve_cell_action,
};
use super::badge::render_readonly_badge;
use super::builders::column_builders;
use super::chrome::Column;
use super::decorate::column_style;
use super::prepared::PreparedColumn;
use crate::sdui::display::display_style;
use crate::sdui::fields::SelectOption;
use crate::sdui::menu::{Menu, MenuItem, MenuPlacement};
use crate::sdui::overlay::OverlayPlacement;
use crate::sdui::schema::{Closure, ClosureCtx, Color, ElementKind, IntoClosure, Size};
use crate::sdui::{Action, Assets, Lazy, RenderSink};
use serde_json::Value;

/// 动作驱动行内选择列：选中目标状态后直接派发动作，或弹出 Popconfirm / Modal 确认。
pub struct ActionSelectColumn {
    column: Column,
    options: Vec<SelectOption>,
    options_resolver: Option<Closure<Vec<SelectOption>>>,
    colors: Vec<(String, Color)>,
    actions: Vec<(String, String)>,
    single_action: Option<String>,
    confirms: Vec<(String, ConfirmConfig)>,
    disabled: Closure<bool>,
}

impl ActionSelectColumn {
    pub fn make(name: impl Into<String>) -> Self {
        let mut column = Column::new(name, ElementKind::TABLE_CELL);
        // 动作列不跟随整行点击跳转，防止展开菜单误触行导航。
        column.record_link = false;
        column.assets = Assets::default().styles([column_style(), display_style()]);
        Self {
            column,
            options: Vec::new(),
            options_resolver: None,
            colors: Vec::new(),
            actions: Vec::new(),
            single_action: None,
            confirms: Vec::new(),
            disabled: Closure::value(false),
        }
    }

    pub fn options(mut self, options: impl IntoIterator<Item = SelectOption>) -> Self {
        self.options.extend(options);
        self
    }

    pub fn options_with(
        mut self,
        options: impl Fn(&ClosureCtx<'_>) -> Vec<SelectOption> + Send + Sync + 'static,
    ) -> Self {
        self.options_resolver = Some(Closure::new(options));
        self
    }

    pub fn color_for(mut self, value: impl Into<String>, color: Color) -> Self {
        let value = value.into();
        self.colors.retain(|(known, _)| known != &value);
        self.colors.push((value, color));
        self
    }

    pub fn colors<S: Into<String>>(mut self, colors: impl IntoIterator<Item = (S, Color)>) -> Self {
        for (value, color) in colors {
            self = self.color_for(value, color);
        }
        self
    }

    pub fn action_for(mut self, value: impl Into<String>, action: impl Into<String>) -> Self {
        let value = value.into();
        self.actions.retain(|(known, _)| known != &value);
        self.actions.push((value, action.into()));
        self
    }

    pub fn action(mut self, name: impl Into<String>) -> Self {
        self.single_action = Some(name.into());
        self
    }

    pub fn confirm_for(
        mut self,
        value: impl Into<String>,
        title: impl IntoClosure<String>,
    ) -> Self {
        self.confirm_entry(value.into()).title = Some(title.into_closure());
        self
    }

    pub fn confirm_for_description(
        mut self,
        value: impl Into<String>,
        description: impl IntoClosure<String>,
    ) -> Self {
        self.confirm_entry(value.into()).description = Some(description.into_closure());
        self
    }

    pub fn confirm_for_color(
        mut self,
        value: impl Into<String>,
        color: impl IntoClosure<Color>,
    ) -> Self {
        self.confirm_entry(value.into()).color = Some(color.into_closure());
        self
    }

    pub fn disabled(self) -> Self {
        self.disabled_if(true)
    }

    pub fn disabled_if(mut self, disabled: impl IntoClosure<bool>) -> Self {
        self.disabled = disabled.into_closure();
        self
    }

    fn confirm_entry(&mut self, value: String) -> &mut ConfirmConfig {
        if let Some(pos) = self.confirms.iter().position(|(known, _)| known == &value) {
            return &mut self.confirms[pos].1;
        }
        self.confirms.push((value, ConfirmConfig::default()));
        &mut self.confirms.last_mut().expect("just pushed").1
    }

    fn resolved_options(&self, ctx: &ClosureCtx<'_>) -> Vec<SelectOption> {
        let mut list = self.options.clone();
        if let Some(resolver) = &self.options_resolver {
            list.extend(resolver.get(ctx));
        }
        list
    }

    fn option_color(&self, value: &str) -> Option<Color> {
        self.colors
            .iter()
            .find(|(known, _)| known == value)
            .map(|(_, color)| *color)
    }

    fn option_action(&self, value: &str) -> Option<(&str, bool)> {
        if let Some((_, action)) = self.actions.iter().find(|(known, _)| known == value) {
            return (!action.is_empty()).then_some((action.as_str(), false));
        }
        self.single_action
            .as_deref()
            .filter(|action| !action.is_empty())
            .map(|action| (action, true))
    }

    fn build_menu_item(
        &self,
        cell: &PreparedColumn<'_>,
        opt_value: &str,
        opt_label: &str,
    ) -> Option<MenuItem> {
        let ctx = cell.ctx();
        let row_key = cell.key();
        let (action_name, is_single) = self.option_action(opt_value)?;
        let default_args = if is_single {
            vec![
                Value::String(row_key.to_string()),
                Value::String(opt_value.to_string()),
            ]
        } else {
            vec![Value::String(row_key.to_string())]
        };
        let mut bound = resolve_cell_action(action_name, cell, default_args)?;
        if is_single && cell.row_action_bindings().is_some() {
            bound = bound.push_argument(Value::String(opt_value.to_string()));
        }
        let item_key = format!("action-select:{}:{opt_value}:{row_key}", cell.column().name);
        let opt_color = self.option_color(opt_value);
        let (col_title, col_desc, col_color) = self
            .confirms
            .iter()
            .find(|(known, _)| known == opt_value)
            .map(|(_, cfg)| cfg.resolve(ctx))
            .unwrap_or((None, None, None));
        Some(match bound {
            BoundRowAction::ModalTrigger {
                action,
                key,
                arguments,
                metadata,
                color,
                modal,
                ..
            } => MenuItem::action(
                Action::make(action)
                    .label(opt_label.to_string())
                    .key(if key.is_empty() { item_key } else { key })
                    .color(opt_color.unwrap_or(color))
                    .modal(*modal)
                    .resolved_wire(arguments, metadata),
            ),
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
            } => popconfirm_menu_item(PopconfirmMenuSpec {
                action,
                label: opt_label.to_string(),
                key: item_key,
                title: col_title.unwrap_or(title),
                description: col_desc.or(description),
                confirm_color: col_color.unwrap_or(confirm_color),
                placement,
                confirm_label,
                cancel_label,
                item_color: opt_color,
                arguments,
                metadata,
            }),
            BoundRowAction::Direct {
                action,
                arguments,
                metadata,
                ..
            } => {
                if let Some(title) = col_title {
                    return Some(popconfirm_menu_item(PopconfirmMenuSpec {
                        action,
                        label: opt_label.to_string(),
                        key: item_key,
                        title,
                        description: col_desc,
                        confirm_color: col_color.unwrap_or(Color::Danger),
                        placement: OverlayPlacement::Start,
                        confirm_label: None,
                        cancel_label: None,
                        item_color: opt_color,
                        arguments,
                        metadata,
                    }));
                }
                let mut item = Action::make(action)
                    .label(opt_label.to_string())
                    .resolved_wire(arguments, metadata);
                if let Some(color) = opt_color {
                    item = item.color(color);
                }
                MenuItem::action(item)
            }
        })
    }
}

impl TableColumn for ActionSelectColumn {
    fn column(&self) -> &Column {
        &self.column
    }

    fn claimed_actions(&self) -> Vec<String> {
        let mut names = Vec::new();
        for (_, action) in &self.actions {
            push_unique_action(&mut names, action);
        }
        if let Some(single) = &self.single_action {
            push_unique_action(&mut names, single);
        }
        names
    }

    fn state_labels(&self, ctx: &ClosureCtx<'_>) -> Vec<(String, String)> {
        self.resolved_options(ctx)
            .into_iter()
            .map(|option| (option.value.get(ctx), option.label.get(ctx)))
            .collect()
    }

    fn cell(&self, cell: &PreparedColumn<'_>, sink: &mut RenderSink<'_>) {
        let ctx = cell.ctx();
        let state = cell.state();
        let options = self.resolved_options(ctx);
        let current_label = options
            .iter()
            .find(|option| option.value.get(ctx) == state)
            .map(|option| option.label.get(ctx))
            .unwrap_or_else(|| cell.display_text());
        let current_color = self.option_color(&state);
        let items: Vec<MenuItem> = if cell.is_selection_locked() || self.disabled.get(ctx) {
            Vec::new()
        } else {
            options
                .into_iter()
                .filter(|option| !option.disabled.get(ctx))
                .filter_map(|option| {
                    let value = option.value.get(ctx);
                    (value != state)
                        .then(|| self.build_menu_item(cell, &value, &option.label.get(ctx)))
                        .flatten()
                })
                .collect()
        };
        if items.is_empty() {
            let badge = Lazy::new(|s: &mut RenderSink<'_>| {
                render_readonly_badge(cell, &state, &current_label, current_color, s);
            });
            // 有选中行时菜单只是暂时收起：外壳留着，这一格照旧不算整行点击区。
            if cell.is_selection_locked() {
                sink.render(crate::view! { <div class="kxed-action-select">{badge}</div> });
            } else {
                sink.render(badge);
            }
            return;
        }
        let menu = Menu::make(current_label.clone())
            .key(format!(
                "action-select:{}:{}",
                cell.column().name,
                cell.key()
            ))
            .aria_label(format!(
                "{}: {current_label}",
                cell.column().header_label(ctx)
            ))
            // light 变体给药丸一层浅色底，与只读降级的 light 徽章同形，可改与不可改只差一个箭头。
            .color(current_color.unwrap_or(Color::Gray))
            .light()
            .size(Size::Xs)
            .class("kxed-action-select-trigger")
            .icon(crate::sdui::icons::chevron_down())
            .icon_after()
            .placement(MenuPlacement::BottomStart)
            .items(items);
        let body = Lazy::new(|s: &mut RenderSink<'_>| menu.render_with_context(ctx, s));
        sink.render(
            crate::view! { <div class="kxed-overlay-anchor kxed-action-select">{body}</div> },
        );
    }
}

column_builders!(ActionSelectColumn);
