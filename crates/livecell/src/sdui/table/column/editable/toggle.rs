//! 开关列与勾选框列，支持状态文字定制与按切换方向触发 Popconfirm 二次确认。

use super::super::builders::{column_builders, column_edit_builders};
use super::super::chrome::Column;
use super::super::prepared::PreparedColumn;
use super::super::TableColumn;
use super::ColumnEdit;
use crate::sdui::overlay::{overlay_style, state_key, OverlayPlacement, ANCHORED_TRANSITION};
use crate::sdui::schema::{Closure, ClosureCtx, Color, ElementKind, IntoClosure, Size};
use crate::sdui::value::is_truthy;
use crate::sdui::{push_style, AttrBag, AttrBagExt, Button, Lazy, RenderSink, RenderSsr};
use serde_json::Value;
use std::time::Duration;

const TOGGLE_CELL: ElementKind = ElementKind::new("kxed-toggle-cell");
const PANEL_REF: &str = "kxedPopconfirmPanel";
const TRIGGER_REF: &str = "kxedPopconfirmTrigger";
const CANCEL_REF: &str = "kxedPopconfirmCancel";
const DISCLOSURE_STATE: &str =
    "kxedDisclosure({trigger: 'kxedPopconfirmTrigger', panel: 'kxedPopconfirmPanel'})";

/// 开关列。支持定制开关文案，以及按开启/关闭方向附加行内 Popconfirm 确认。
pub struct ToggleColumn {
    column: Column,
    edit: ColumnEdit,
    on_label: Option<Closure<String>>,
    off_label: Option<Closure<String>>,
    show_labels: bool,
    confirm_on: Option<Closure<String>>,
    confirm_off: Option<Closure<String>>,
    confirm_description: Option<Closure<String>>,
    confirm_color: Closure<Color>,
    confirm_placement: OverlayPlacement,
}

impl ToggleColumn {
    pub fn make(name: impl Into<String>) -> Self {
        Self {
            column: ColumnEdit::column(name),
            edit: ColumnEdit::new(Duration::ZERO),
            on_label: None,
            off_label: None,
            show_labels: true,
            confirm_on: None,
            confirm_off: None,
            confirm_description: None,
            confirm_color: Closure::value(Color::Danger),
            confirm_placement: OverlayPlacement::Top,
        }
    }

    pub fn on_label(mut self, label: impl IntoClosure<String>) -> Self {
        self.on_label = Some(label.into_closure());
        self
    }

    pub fn off_label(mut self, label: impl IntoClosure<String>) -> Self {
        self.off_label = Some(label.into_closure());
        self
    }

    /// 隐藏状态文字仅留滑块。
    pub fn without_labels(mut self) -> Self {
        self.show_labels = false;
        self
    }

    /// 无论开启还是关闭都先弹出确认框。
    pub fn confirm(mut self, title: impl IntoClosure<String>) -> Self {
        let title = title.into_closure();
        self.confirm_on = Some(title.clone());
        self.confirm_off = Some(title);
        self
    }

    /// 仅在当前为开启状态、点击关闭时弹出确认框。
    pub fn confirm_turn_off(mut self, title: impl IntoClosure<String>) -> Self {
        self.confirm_off = Some(title.into_closure());
        self
    }

    /// 仅在当前为关闭状态、点击开启时弹出确认框。
    pub fn confirm_turn_on(mut self, title: impl IntoClosure<String>) -> Self {
        self.confirm_on = Some(title.into_closure());
        self
    }

    pub fn confirm_description(mut self, description: impl IntoClosure<String>) -> Self {
        self.confirm_description = Some(description.into_closure());
        self
    }

    pub fn confirm_color(mut self, color: impl IntoClosure<Color>) -> Self {
        self.confirm_color = color.into_closure();
        self
    }

    pub fn confirm_placement(mut self, placement: OverlayPlacement) -> Self {
        self.confirm_placement = placement;
        self
    }

    fn label_texts(&self, ctx: &ClosureCtx<'_>) -> (String, String) {
        let on_text = match &self.on_label {
            Some(label) => label.get(ctx),
            None => crate::sdui::i18n::msg("sdui-toggle-on").get(ctx),
        };
        let off_text = match &self.off_label {
            Some(label) => label.get(ctx),
            None => crate::sdui::i18n::msg("sdui-toggle-off").get(ctx),
        };
        (on_text, off_text)
    }

    fn render_switch(&self, cell: &PreparedColumn<'_>, attrs: &AttrBag, sink: &mut RenderSink<'_>) {
        if !self.show_labels {
            sink.render(crate::view! { <input ..attrs> });
            return;
        }
        let wrap_class = TOGGLE_CELL.default_classes();
        let on_class = ElementKind::TOGGLE_ON.default_classes();
        let off_class = ElementKind::TOGGLE_OFF.default_classes();
        let (on_text, off_text) = self.label_texts(cell.ctx());
        sink.render(crate::view! {
            <span class={wrap_class}>
                <input ..attrs>
                <span class={on_class}>{&on_text}</span>
                <span class={off_class}>{&off_text}</span>
            </span>
        });
    }

    fn render_confirmed(
        &self,
        cell: &PreparedColumn<'_>,
        current: bool,
        title: &str,
        sink: &mut RenderSink<'_>,
    ) {
        crate::sdui::bundles::push_sdui_components(sink);
        let ctx = cell.ctx();
        let token = state_key(&cell.field_path(), "toggle-confirm");
        let panel_id = format!("kxed-popconfirm-{token}");
        let title_id = format!("{panel_id}-title");
        let description_id = format!("{panel_id}-description");
        let target = cell.field_target();
        let target_json = serde_json::to_string(&target).expect("field target serializes");

        // 确认前不挂 wire model 并阻止原生勾选翻转，等确认按钮发 `$edit` 并成功后由 server 回刷。
        let mut trigger_attrs = AttrBag::new()
            .class(ElementKind::TOGGLE.default_classes())
            .aria("label", cell.column().header_label(ctx))
            .attr("type", "checkbox")
            .role("switch")
            .attr("x-ref", TRIGGER_REF)
            .attr("x-on:click.prevent", format!("toggle('{CANCEL_REF}')"))
            .attr("x-bind:aria-expanded", "open ? 'true' : 'false'")
            .aria("haspopup", "dialog")
            .aria("controls", &panel_id);
        if current {
            trigger_attrs = trigger_attrs.bool_attr("checked", true);
        }

        let description = self.confirm_description.as_ref().map(|d| d.get(ctx));
        let mut panel_attrs = AttrBag::new()
            .id(&panel_id)
            .class("kxed-overlay-panel kxed-popconfirm-panel")
            .data("placement", self.confirm_placement.token())
            .role("alertdialog")
            .aria("labelledby", &title_id)
            .tabindex(-1)
            .attr("x-ref", PANEL_REF)
            .attr("x-show", "open")
            .attr("x-cloak", "")
            .attr("x-on:keydown.tab", "trap($event)");
        for (name, value) in ANCHORED_TRANSITION {
            panel_attrs = panel_attrs.attr(name, value);
        }
        if description.is_some() {
            panel_attrs = panel_attrs.aria("describedby", &description_id);
        }

        let cancel = Button::make(ctx.sdui("sdui-cancel"))
            .color(Color::Default)
            .outlined()
            .size(Size::Sm)
            .alpine("x-ref", CANCEL_REF)
            .alpine("x-on:click", "dismiss()");
        let confirm = Button::make(ctx.sdui("sdui-confirm"))
            .color(self.confirm_color.get(ctx))
            .size(Size::Sm)
            .extra_attribute("data-livecell-update", target)
            .extra_attribute(
                "data-livecell-update-value",
                if current { "false" } else { "true" },
            )
            .extra_attribute("data-livecell-optimistic", "false");

        let anchor_attrs = AttrBag::new()
            .class("kxed-overlay-anchor kxed-popconfirm")
            .data("livecell-key", format!("popconfirm:{token}"))
            .attr("x-data", DISCLOSURE_STATE)
            .attr("x-on:click.outside", "release()")
            .attr("x-on:keydown.escape", "escape($event)")
            .attr(
                "x-on:kxed:message-completed.dot.window",
                format!("completed($event, {target_json})"),
            );

        let trigger =
            Lazy::new(|s: &mut RenderSink<'_>| self.render_switch(cell, &trigger_attrs, s));
        let actions = Lazy::new(|s: &mut RenderSink<'_>| {
            cancel.render_with_context(ctx, s);
            confirm.render_with_context(ctx, s);
        });
        let description_id_ref = description_id.as_str();
        crate::view! {
            <div ..anchor_attrs>
                {trigger}
                <div ..panel_attrs>
                    <p id={title_id.as_str()} class="kxed-popconfirm-title">{title}</p>
                    @if let Some(ref text) = description {
                        <p id={description_id_ref} class="kxed-popconfirm-description">{text}</p>
                    }
                    <div class="kxed-popconfirm-actions">{actions}</div>
                </div>
            </div>
        }
        .render_to(sink);
        push_style(sink, overlay_style());
    }
}

impl TableColumn for ToggleColumn {
    fn column(&self) -> &Column {
        &self.column
    }

    fn cell(&self, cell: &PreparedColumn<'_>, sink: &mut RenderSink<'_>) {
        let disabled = self.edit.is_disabled_in(cell);
        let current = is_truthy(cell.value());
        let confirm_title = if disabled {
            None
        } else if current {
            self.confirm_off.as_ref()
        } else {
            self.confirm_on.as_ref()
        };
        if let Some(title) = confirm_title {
            let title = title.get(cell.ctx());
            self.render_confirmed(cell, current, &title, sink);
            return;
        }
        let mut attrs = self
            .edit
            .attributes(cell, ElementKind::TOGGLE, "change")
            .attr("type", "checkbox")
            .role("switch");
        if current {
            attrs = attrs.bool_attr("checked", true);
        }
        if disabled {
            attrs = attrs.bool_attr("disabled", true);
        }
        self.render_switch(cell, &attrs, sink);
    }

    fn accepts_edit(&self, cell: &PreparedColumn<'_>, value: &Value) -> bool {
        value.is_boolean() && !self.edit.is_disabled_in(cell)
    }

    fn inline_action(&self) -> Option<&str> {
        self.edit.inline_action.as_deref()
    }

    fn inline_procedure(&self) -> Option<&'static str> {
        self.edit.procedure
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
        let mut attrs = self
            .edit
            .attributes(cell, ElementKind::CHECKBOX, "change")
            .attr("type", "checkbox");
        if is_truthy(cell.value()) {
            attrs = attrs.bool_attr("checked", true);
        }
        if self.edit.is_disabled_in(cell) {
            attrs = attrs.bool_attr("disabled", true);
        }
        sink.render(crate::view! {
            <input ..&attrs>
        });
    }

    fn accepts_edit(&self, cell: &PreparedColumn<'_>, value: &Value) -> bool {
        value.is_boolean() && !self.edit.is_disabled_in(cell)
    }

    fn inline_action(&self) -> Option<&str> {
        self.edit.inline_action.as_deref()
    }

    fn inline_procedure(&self) -> Option<&'static str> {
        self.edit.procedure
    }
}

column_builders!(ToggleColumn);
column_builders!(CheckboxColumn);
column_edit_builders!(ToggleColumn);
column_edit_builders!(CheckboxColumn);
