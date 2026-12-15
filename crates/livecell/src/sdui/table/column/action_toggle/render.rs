//! `ActionToggleColumn` 的开关 DOM、Popconfirm 与 Modal 渲染实现。

use super::super::action_binding::BoundRowAction;
use super::super::prepared::PreparedColumn;
use super::ActionToggleColumn;
use crate::sdui::overlay::{overlay_style, state_key, OverlayPlacement, ANCHORED_TRANSITION};
use crate::sdui::schema::{ClosureCtx, Color, Size};
use crate::sdui::{push_style, AttrBag, AttrBagExt, Button, Lazy, RenderSink, RenderSsr};
use serde_json::Value;

const PANEL_REF: &str = "kxedPopconfirmPanel";
const TRIGGER_REF: &str = "kxedPopconfirmTrigger";
const CANCEL_REF: &str = "kxedPopconfirmCancel";
const DISCLOSURE_STATE: &str =
    "kxedDisclosure({trigger: 'kxedPopconfirmTrigger', panel: 'kxedPopconfirmPanel'})";
const MODAL_STATE: &str = "kxedDisclosure({trigger: 'kxedActionTrigger', panel: 'kxedModalPanel'})";

pub(super) struct PopconfirmView {
    pub action: String,
    pub arguments: Vec<Value>,
    pub metadata: Value,
    pub title: String,
    pub description: Option<String>,
    pub confirm_label: Option<String>,
    pub cancel_label: Option<String>,
    pub confirm_color: Color,
    pub placement: OverlayPlacement,
}

impl ActionToggleColumn {
    pub(super) fn switch_attrs(&self, cell: &PreparedColumn<'_>, current_on: bool) -> AttrBag {
        AttrBag::new()
            .attr("type", "button")
            .role("switch")
            .aria("checked", if current_on { "true" } else { "false" })
            .aria("label", cell.column().header_label(cell.ctx()))
            .class("kxed-action-toggle-switch")
    }

    pub(super) fn render_switch(
        &self,
        ctx: &ClosureCtx<'_>,
        current_on: bool,
        attrs: &AttrBag,
        sink: &mut RenderSink<'_>,
    ) {
        let label = self.show_labels.then(|| match current_on {
            true => self
                .on_label
                .as_ref()
                .map_or_else(|| ctx.sdui("sdui-toggle-on"), |l| l.get(ctx)),
            false => self
                .off_label
                .as_ref()
                .map_or_else(|| ctx.sdui("sdui-toggle-off"), |l| l.get(ctx)),
        });
        sink.render(crate::view! {
            <button ..attrs></button>
            @if let Some(ref text) = label {
                <span class="kxed-action-toggle-label">{text}</span>
            }
        });
    }

    pub(super) fn render_wrapped_switch(
        &self,
        cell: &PreparedColumn<'_>,
        current_on: bool,
        unique_key: &str,
        attrs: AttrBag,
        sink: &mut RenderSink<'_>,
    ) {
        let anchor = AttrBag::new()
            .class("kxed-overlay-anchor kxed-action kxed-action-toggle")
            .data("livecell-key", unique_key);
        let body = Lazy::new(|s: &mut RenderSink<'_>| {
            self.render_switch(cell.ctx(), current_on, &attrs, s)
        });
        crate::view! { <div ..anchor>{body}</div> }.render_to(sink);
    }

    pub(super) fn render_popconfirm(
        &self,
        cell: &PreparedColumn<'_>,
        current_on: bool,
        unique_key: &str,
        view: PopconfirmView,
        sink: &mut RenderSink<'_>,
    ) {
        crate::sdui::bundles::push_sdui_components(sink);
        let ctx = cell.ctx();
        let token = state_key(unique_key, "action-toggle");
        let panel_id = format!("kxed-popconfirm-{token}");
        let title_id = format!("{panel_id}-title");
        let desc_id = format!("{panel_id}-description");
        let action_json = serde_json::to_string(&view.action).expect("action name serializes");
        let trigger_attrs = self
            .switch_attrs(cell, current_on)
            .attr("x-ref", TRIGGER_REF)
            .attr("x-on:click.prevent", format!("toggle('{CANCEL_REF}')"))
            .attr("x-bind:aria-expanded", "open ? 'true' : 'false'")
            .aria("haspopup", "dialog")
            .aria("controls", &panel_id);
        let mut panel_attrs = AttrBag::new()
            .id(&panel_id)
            .class("kxed-overlay-panel kxed-popconfirm-panel")
            .data("placement", view.placement.token())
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
        if view.description.is_some() {
            panel_attrs = panel_attrs.aria("describedby", &desc_id);
        }
        let cancel = Button::make(view.cancel_label.unwrap_or_else(|| ctx.sdui("sdui-cancel")))
            .color(Color::Default)
            .outlined()
            .size(Size::Sm)
            .alpine("x-ref", CANCEL_REF)
            .alpine("x-on:click", "dismiss()");
        let confirm = Button::make(
            view.confirm_label
                .unwrap_or_else(|| ctx.sdui("sdui-confirm")),
        )
        .color(view.confirm_color)
        .size(Size::Sm)
        .action(view.action)
        .arguments(view.arguments)
        .metadata(view.metadata);
        let anchor_attrs = AttrBag::new()
            .class("kxed-overlay-anchor kxed-action kxed-popconfirm kxed-action-toggle")
            .data("livecell-key", unique_key)
            .attr("x-data", DISCLOSURE_STATE)
            .attr("x-on:click.outside", "release()")
            .attr("x-on:keydown.escape", "escape($event)")
            .attr(
                "x-on:kxed:message-completed.dot.window",
                format!("completed($event, {action_json})"),
            );
        let trigger = Lazy::new(|s: &mut RenderSink<'_>| {
            self.render_switch(ctx, current_on, &trigger_attrs, s)
        });
        let actions = Lazy::new(|s: &mut RenderSink<'_>| {
            cancel.render_with_context(ctx, s);
            confirm.render_with_context(ctx, s);
        });
        let desc_id_ref = desc_id.as_str();
        crate::view! {
            <div ..anchor_attrs>
                {trigger}
                <div ..panel_attrs>
                    <p id={title_id.as_str()} class="kxed-popconfirm-title">{view.title}</p>
                    @if let Some(ref text) = view.description {
                        <p id={desc_id_ref} class="kxed-popconfirm-description">{text}</p>
                    }
                    <div class="kxed-popconfirm-actions">{actions}</div>
                </div>
            </div>
        }
        .render_to(sink);
        push_style(sink, overlay_style());
    }

    pub(super) fn render_modal(
        &self,
        cell: &PreparedColumn<'_>,
        current_on: bool,
        unique_key: &str,
        bound: BoundRowAction,
        sink: &mut RenderSink<'_>,
    ) {
        let BoundRowAction::ModalTrigger {
            action,
            key,
            arguments,
            metadata,
            label,
            color,
            modal,
            ..
        } = bound
        else {
            return;
        };
        crate::sdui::bundles::push_sdui_components(sink);
        crate::sdui::bundles::push_ui_extras(sink);
        let ctx = cell.ctx();
        let modal_key = if key.is_empty() {
            unique_key
        } else {
            key.as_str()
        };
        let heading = if label.is_empty() {
            cell.column().header_label(ctx)
        } else {
            label
        };
        let trigger_attrs = self
            .switch_attrs(cell, current_on)
            .attr("x-ref", "kxedActionTrigger")
            .attr("x-on:click", "show('panel')")
            .attr("x-bind:aria-expanded", "open ? 'true' : 'false'")
            .aria("haspopup", "dialog");
        let anchor_attrs = AttrBag::new()
            .class("kxed-overlay-anchor kxed-action kxed-action-toggle")
            .data("livecell-key", unique_key)
            .attr("x-data", MODAL_STATE);
        let body = Lazy::new(|s: &mut RenderSink<'_>| {
            self.render_switch(ctx, current_on, &trigger_attrs, s);
            modal.render_with_context(
                ctx,
                color,
                modal_key,
                &action,
                &heading,
                arguments.clone(),
                metadata.clone(),
                s,
            );
        });
        crate::view! { <div ..anchor_attrs>{body}</div> }.render_to(sink);
    }
}
