//! modal 的 HTML：对话框语义、焦点陷阱与作用域化的表单。表单节点在 `$modal:<key>` 作用域下渲染，字段名因此与页面字段互不覆盖。

use super::{Modal, CLOSE_EXPRESSION};
use crate::hooks::{HookPayload, OverlayHook};
use crate::sdui::schema::{ClosureCtx, Color, ElementKind};
use crate::sdui::{Button, Html, HtmlButton, HtmlDiv, HtmlH2, HtmlP, HtmlSpan, ToHtml};
use serde_json::Value;

/// 面板在 Alpine 作用域里的 `x-ref` 名字，打开时聚焦与焦点陷阱都靠它取到面板。
const PANEL_REF: &str = "kxedModalPanel";

/// 根整体淡入淡出、面板同时缩放，actions.css 按根上的阶段 class 取起止态。
const TRANSITION: [(&str, &str); 4] = [
    ("x-transition:enter", "kxed-modal-enter"),
    ("x-transition:enter-start", "kxed-modal-hidden"),
    ("x-transition:leave", "kxed-modal-leave"),
    ("x-transition:leave-end", "kxed-modal-hidden"),
];

#[allow(clippy::too_many_arguments)]
pub(super) fn render(
    modal: &Modal,
    ctx: &ClosureCtx<'_>,
    trigger_color: Color,
    key: &str,
    action: &str,
    heading: &str,
    arguments: Vec<Value>,
    metadata: Value,
) -> Html {
    let token = percent_encoding::utf8_percent_encode(key, percent_encoding::NON_ALPHANUMERIC);
    let heading_id = format!("kxed-modal-{token}-heading");
    let description = modal
        .description
        .as_ref()
        .map(|description| description.get(ctx));
    let mut panel = HtmlDiv::new()
        .class("kxed-modal-panel")
        .role("dialog")
        .aria("modal", "true")
        .aria("labelledby", &heading_id)
        .data("livecell-validate-scope", "")
        .tabindex(-1)
        .attr("x-ref", PANEL_REF)
        .attr("x-on:keydown.tab", "trap($event)");
    if description.is_some() {
        panel = panel.aria("describedby", format!("kxed-modal-{token}-description"));
    }
    panel = panel.child(header(modal, ctx, &heading_id, heading));
    if let Some(error) = ctx.validation_error(&super::modal_scope(key)) {
        panel = panel.child(
            HtmlP::new()
                .class("kxed-modal-error")
                .role("alert")
                .child(Html::text(error)),
        );
    }
    if let Some(description) = description {
        panel = panel.child(
            HtmlP::new()
                .id(format!("kxed-modal-{token}-description"))
                .class("kxed-modal-description")
                .child(Html::text(&description)),
        );
    }
    let (body_div, backdrop_close) = body(modal, ctx, key);
    panel = panel.child(body_div).child(footer(
        modal,
        ctx,
        trigger_color,
        key,
        action,
        arguments,
        metadata,
    ));
    root(modal, ctx, action, panel, backdrop_close)
}

fn header(modal: &Modal, ctx: &ClosureCtx<'_>, heading_id: &str, heading: &str) -> HtmlDiv {
    let mut header = HtmlDiv::new().class(ElementKind::MODAL_HEADER.default_classes());
    if let Some(icon) = &modal.icon {
        header = header.child(
            HtmlSpan::new()
                .class(ElementKind::ACTION_ICON.default_classes())
                .aria("hidden", "true")
                .child(icon.get(ctx)),
        );
    }
    header = header.child(
        HtmlH2::new()
            .id(heading_id)
            .class("kxed-modal-heading")
            .child(Html::text(heading)),
    );
    if modal.closable.get(ctx) {
        header = header.child(
            HtmlButton::new()
                .r#type("button")
                .class(ElementKind::MODAL_CLOSE.default_classes())
                .aria("label", modal.close_label.get(ctx))
                .attr("x-on:click", CLOSE_EXPRESSION)
                .child(crate::sdui::close_icon()),
        );
    }
    header
}

/// 表单节点在 modal 自己的作用域下渲染：字段名前缀是 `$modal:<key>`，两个 modal 同时声明 `reason` 也各写各的 store 键。
fn body(modal: &Modal, ctx: &ClosureCtx<'_>, key: &str) -> (HtmlDiv, bool) {
    let scope = super::modal_scope(key);
    let form = ctx.for_page_scope(&scope);
    let rendered = modal.schema.get(&form).render(&form);
    let backdrop_close = modal.resolve_backdrop_close(ctx, rendered.rendered());
    let payload = HookPayload::Overlay {
        id: Some(key),
        kind: "modal",
    };
    let mut div = HtmlDiv::new().class("kxed-modal-body");
    if let Some(before) = ctx
        .render_ctx()
        .and_then(|rc| rc.render_hook_html(OverlayHook::ModalBodyBefore, payload))
    {
        div = div.child(before);
    }
    div = div.child(rendered);
    if let Some(after) = ctx
        .render_ctx()
        .and_then(|rc| rc.render_hook_html(OverlayHook::ModalBodyAfter, payload))
    {
        div = div.child(after);
    }
    (div, backdrop_close)
}

#[allow(clippy::too_many_arguments)]
fn footer(
    modal: &Modal,
    ctx: &ClosureCtx<'_>,
    trigger_color: Color,
    key: &str,
    action: &str,
    arguments: Vec<Value>,
    metadata: Value,
) -> HtmlDiv {
    let cancel = Button::make(modal.cancel_label.get(ctx))
        .color(Color::Default)
        .outlined()
        .alpine("x-on:click", CLOSE_EXPRESSION);
    let submit = Button::make(modal.submit_label.get(ctx))
        .color(modal.resolve_color(ctx, trigger_color))
        .action(action.to_string())
        .arguments(arguments)
        .metadata(metadata)
        .extra_attribute("data-livecell-validate", "true");
    let payload = HookPayload::Overlay {
        id: Some(key),
        kind: "modal",
    };
    let mut div = HtmlDiv::new().class(ElementKind::MODAL_FOOTER.default_classes());
    if let Some(before) = ctx
        .render_ctx()
        .and_then(|rc| rc.render_hook_html(OverlayHook::ModalFooterBefore, payload))
    {
        div = div.child(before);
    }
    div = div
        .child(cancel.render_with_context(ctx))
        .child(submit.render_with_context(ctx));
    if let Some(after) = ctx
        .render_ctx()
        .and_then(|rc| rc.render_hook_html(OverlayHook::ModalFooterAfter, payload))
    {
        div = div.child(after);
    }
    div
}

fn root(
    modal: &Modal,
    ctx: &ClosureCtx<'_>,
    action: &str,
    panel: HtmlDiv,
    backdrop_close: bool,
) -> Html {
    let action_json = serde_json::to_string(action).expect("action name serializes");
    let backdrop_token = if backdrop_close { "true" } else { "false" };
    let mut backdrop = HtmlDiv::new()
        .class("kxed-modal-backdrop")
        .data("kxed-backdrop-close", backdrop_token);
    if backdrop_close {
        backdrop = backdrop.attr("x-on:click", CLOSE_EXPRESSION);
    }
    let mut root = HtmlDiv::new()
        .class("kxed-modal")
        .data("kxed-backdrop-close", backdrop_token)
        .attr("x-show", "open")
        .attr("x-cloak", "")
        .attr(
            "x-on:kxed:message-completed.dot.window",
            format!("completed($event, {action_json})"),
        )
        .child(backdrop)
        .child(panel);
    for (name, value) in TRANSITION {
        root = root.attr(name, value);
    }
    if let Some(size) = modal.size.get(ctx).data_value() {
        root = root.data(crate::sdui::OverlaySize::DATA, size);
    }
    if modal.close_on_escape.get(ctx) {
        root = root.attr("x-on:keydown.escape.window", "escape($event)");
    }
    root.to_html().with_assets(&modal.assets)
}
