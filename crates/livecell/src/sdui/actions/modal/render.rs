//! modal 的 HTML：对话框语义、焦点陷阱与作用域化的表单。表单节点在 `$modal:<key>` 作用域下渲染，字段名因此与页面字段互不覆盖。

use super::{Modal, CLOSE_EXPRESSION};
use crate::hooks::{HookPayload, OverlayHook};
use crate::sdui::schema::{ClosureCtx, Color, ElementKind};
use crate::sdui::{
    push_assets, AttrBag, AttrBagExt, Button, HtmlBuffer, Lazy, PreEscaped, RenderSink, RenderSsr,
};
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
    sink: &mut RenderSink<'_>,
) {
    let token = percent_encoding::utf8_percent_encode(key, percent_encoding::NON_ALPHANUMERIC);
    let heading_id = format!("kxed-modal-{token}-heading");
    let description_id = format!("kxed-modal-{token}-description");
    let description = modal
        .description
        .as_ref()
        .map(|description| description.get(ctx));

    let scope = super::modal_scope(key);
    let form = ctx.for_page_scope(&scope);
    let mut body_buf = HtmlBuffer::new();
    {
        let mut body_sink = RenderSink::new(&mut body_buf, sink.assets);
        modal.schema.get(&form).render(&form, &mut body_sink);
    }
    let body_html = body_buf.into_string();
    let backdrop_close = modal.resolve_backdrop_close(ctx, &body_html);
    let backdrop_token = if backdrop_close { "true" } else { "false" };

    let action_json = serde_json::to_string(action).expect("action name serializes");
    let mut root_attrs = AttrBag::new()
        .class("kxed-modal")
        .data("kxed-backdrop-close", backdrop_token)
        .attr("x-show", "open")
        .attr("x-cloak", "")
        .attr(
            "x-on:kxed:message-completed.dot.window",
            format!("completed($event, {action_json})"),
        );
    for (name, value) in TRANSITION {
        root_attrs = root_attrs.attr(name, value);
    }
    if let Some(size) = modal.size.get(ctx).data_value() {
        root_attrs = root_attrs.data(crate::sdui::OverlaySize::DATA, size);
    }
    if modal.close_on_escape.get(ctx) {
        root_attrs = root_attrs.attr("x-on:keydown.escape.window", "escape($event)");
    }

    let mut backdrop_attrs = AttrBag::new()
        .class("kxed-modal-backdrop")
        .data("kxed-backdrop-close", backdrop_token);
    if backdrop_close {
        backdrop_attrs = backdrop_attrs.attr("x-on:click", CLOSE_EXPRESSION);
    }

    let mut panel_attrs = AttrBag::new()
        .class("kxed-modal-panel")
        .role("dialog")
        .aria("modal", "true")
        .aria("labelledby", &heading_id)
        .data("livecell-validate-scope", "")
        .tabindex(-1)
        .attr("x-ref", PANEL_REF)
        .attr("x-on:keydown.tab", "trap($event)");
    if description.is_some() {
        panel_attrs = panel_attrs.aria("describedby", &description_id);
    }

    let error = ctx.validation_error(&scope);
    let header_view = Lazy::new(|sink: &mut RenderSink<'_>| {
        write_header(modal, ctx, &heading_id, heading, sink);
    });
    let body_view = Lazy::new(|sink: &mut RenderSink<'_>| {
        write_body(ctx, key, &body_html, sink);
    });
    let footer_view = Lazy::new(|sink: &mut RenderSink<'_>| {
        write_footer(
            modal,
            ctx,
            trigger_color,
            key,
            action,
            arguments.clone(),
            metadata.clone(),
            sink,
        );
    });

    let description_id_ref = description_id.as_str();
    crate::view! {
        <div ..root_attrs>
            <div ..backdrop_attrs></div>
            <div ..panel_attrs>
                {header_view}
                @if let Some(error) = error {
                    <p class="kxed-modal-error" role="alert">{error}</p>
                }
                @if let Some(ref description) = description {
                    <p id={description_id_ref} class="kxed-modal-description">{description}</p>
                }
                {body_view}
                {footer_view}
            </div>
        </div>
    }
    .render_to(sink);
    push_assets(sink, &modal.assets);
}

fn write_header(
    modal: &Modal,
    ctx: &ClosureCtx<'_>,
    heading_id: &str,
    heading: &str,
    sink: &mut RenderSink<'_>,
) {
    let icon = modal.icon.as_ref().map(|icon| icon.get(ctx));
    let closable = modal.closable.get(ctx);
    let close_label = if closable {
        Some(modal.close_label.get(ctx))
    } else {
        None
    };
    crate::view! {
        <div class={ElementKind::MODAL_HEADER.default_classes()}>
            @if let Some(ref icon) = icon {
                <span class={ElementKind::ACTION_ICON.default_classes()} aria-hidden="true">
                    {PreEscaped(icon.0.as_str())}
                </span>
            }
            <h2 id={heading_id} class="kxed-modal-heading">{heading}</h2>
            @if let Some(ref label) = close_label {
                <button
                    type="button"
                    class={ElementKind::MODAL_CLOSE.default_classes()}
                    aria-label={label.as_str()}
                    x-on:click={CLOSE_EXPRESSION}
                >
                    <span class="kxed-close-icon" aria-hidden="true">
                        <svg viewBox="0 0 24 24" width="16" height="16" fill="none" stroke="currentColor" stroke-width="2" stroke-linecap="round" stroke-linejoin="round">
                            <path d="M18 6 6 18"></path>
                            <path d="m6 6 12 12"></path>
                        </svg>
                    </span>
                </button>
            }
        </div>
    }
    .render_to(sink);
}

/// 表单节点在 modal 自己的作用域下渲染：字段名前缀是 `$modal:<key>`，两个 modal 同时声明 `reason` 也各写各的 store 键。
fn write_body(ctx: &ClosureCtx<'_>, key: &str, body_html: &str, sink: &mut RenderSink<'_>) {
    let payload = HookPayload::Overlay {
        id: Some(key),
        kind: "modal",
    };
    let content = Lazy::new(|sink: &mut RenderSink<'_>| {
        if let Some(rc) = ctx.render_ctx() {
            rc.render_hook_to(OverlayHook::ModalBodyBefore, payload, sink);
        }
        sink.buf.push_raw(body_html);
        if let Some(rc) = ctx.render_ctx() {
            rc.render_hook_to(OverlayHook::ModalBodyAfter, payload, sink);
        }
    });
    crate::view! {
        <div class="kxed-modal-body">{content}</div>
    }
    .render_to(sink);
}

#[allow(clippy::too_many_arguments)]
fn write_footer(
    modal: &Modal,
    ctx: &ClosureCtx<'_>,
    trigger_color: Color,
    key: &str,
    action: &str,
    arguments: Vec<Value>,
    metadata: Value,
    sink: &mut RenderSink<'_>,
) {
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
    let content = Lazy::new(|sink: &mut RenderSink<'_>| {
        if let Some(rc) = ctx.render_ctx() {
            rc.render_hook_to(OverlayHook::ModalFooterBefore, payload, sink);
        }
        cancel.render_with_context(ctx, sink);
        submit.render_with_context(ctx, sink);
        if let Some(rc) = ctx.render_ctx() {
            rc.render_hook_to(OverlayHook::ModalFooterAfter, payload, sink);
        }
    });
    crate::view! {
        <div class={ElementKind::MODAL_FOOTER.default_classes()}>{content}</div>
    }
    .render_to(sink);
}
