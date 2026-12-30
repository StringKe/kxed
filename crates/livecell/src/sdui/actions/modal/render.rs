//! modal 的 HTML：开合 input、遮罩外壳，以及仅在打开时渲染的面板（对话框语义、焦点陷阱与作用域化的表单）。表单节点在 `$modal:<key>` 作用域下渲染，字段名因此与页面字段互不覆盖。

use super::preview::{PreviewState, preview_back_action, step1_submit_action, step1_submit_label};
use super::{CLOSE_EXPRESSION, Modal};
use crate::hooks::{HookPayload, OverlayHook};
use crate::sdui::schema::{ClosureCtx, Color, ElementKind};
use crate::sdui::{
    AttrBag, AttrBagExt, Button, HtmlBuffer, Lazy, PreEscaped, RenderSink, RenderSsr, push_assets,
};
use serde_json::Value;

/// 开合隐藏 input 的 `x-ref` 名字，与 runtime `kxedDisclosure` 一致。面板不用 x-ref：它随 morph 挂进 Portal，组件按根的直接子元素现取。
const STATE_REF: &str = "kxedModalState";

/// 根整体淡入淡出、面板同时缩放，actions.css 按根上的阶段 class 取起止态。
pub(crate) const TRANSITION: [(&str, &str); 4] = [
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
    let open = super::is_open(ctx, key);
    // 点遮罩默认关闭；没有显式声明时属性留空，浏览器守卫在表单已改动时才拦截并抖动提示。
    let explicit_backdrop = modal
        .close_on_backdrop_click
        .as_ref()
        .map(|allow| allow.get(ctx));
    let backdrop_close = explicit_backdrop.unwrap_or(true);
    let backdrop_token = match explicit_backdrop {
        Some(true) => "true",
        Some(false) => "false",
        None => "",
    };

    let action_json = serde_json::to_string(action).expect("action name serializes");
    let mut root_attrs = AttrBag::new()
        .class("kxed-modal")
        .data("livecell-key", format!("modal:{key}"))
        .data("kxed-backdrop-close", backdrop_token)
        .attr("x-show", "open")
        .attr("x-bind:data-kxed-open", "open")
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
    } else {
        root_attrs = root_attrs.data("kxed-escape-close", "false");
    }

    let mut backdrop_attrs = AttrBag::new()
        .class("kxed-modal-backdrop")
        .data("kxed-backdrop-close", backdrop_token);
    if backdrop_close {
        backdrop_attrs = backdrop_attrs.attr("x-on:click", CLOSE_EXPRESSION);
    }

    let panel = Lazy::new(|sink: &mut RenderSink<'_>| {
        if open {
            write_panel(
                modal,
                ctx,
                trigger_color,
                key,
                action,
                heading,
                arguments.clone(),
                metadata.clone(),
                sink,
            );
        }
    });
    let path = super::modal_open_field(key);
    write_state_input(&path, open, sink);
    crate::view! {
        <div ..root_attrs>
            <div ..backdrop_attrs></div>
            {panel}
        </div>
    }
    .render_to(sink);
    push_assets(sink, &modal.assets);
}

/// 承载开合的隐藏 input：model 绑定让 runtime 在开合时立即回传，服务端据此重绘出面板。
fn write_state_input(path: &str, open: bool, sink: &mut RenderSink<'_>) {
    let marker = format!("field:{path}");
    let value = if open { "true" } else { "false" };
    crate::view! {
        <input
            type="hidden"
            value={value}
            x-ref={STATE_REF}
            data-livecell-model={marker.as_str()}
            data-livecell-debounce="0"
        >
    }
    .render_to(sink);
}

#[allow(clippy::too_many_arguments)]
fn write_panel(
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
    let preview = PreviewState::from_scope(ctx, &scope);
    let form = modal.form_ctx(ctx, &scope);
    let mut body_buf = HtmlBuffer::new();
    let mut columns = None;
    {
        let mut body_sink = RenderSink::new(&mut body_buf, sink.assets);
        if let Some(ref preview) = preview {
            preview.render_card(ctx, &scope, &mut body_sink);
        } else {
            let schema = modal.schema.get(&form);
            columns = schema.columns_style();
            schema.render(&form, &mut body_sink);
        }
    }
    let body_html = body_buf.into_string();

    let mut panel_attrs = AttrBag::new()
        .class("kxed-modal-panel")
        .role("dialog")
        .aria("modal", "true")
        .aria("labelledby", &heading_id)
        .data("livecell-validate-scope", "")
        .tabindex(-1)
        .attr("x-init", "panelReady()")
        .attr("x-on:keydown.tab", "trap($event)");
    if description.is_some() {
        panel_attrs = panel_attrs.aria("describedby", &description_id);
    }

    let error = if preview.is_some() {
        None
    } else {
        ctx.validation_error(&scope)
    };
    let header_view = Lazy::new(|sink: &mut RenderSink<'_>| {
        write_header(modal, ctx, &heading_id, heading, sink);
    });
    let body_view = Lazy::new(|sink: &mut RenderSink<'_>| {
        write_body(ctx, key, &body_html, columns.as_deref(), sink);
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
            preview.as_ref(),
            sink,
        );
    });

    let description_id_ref = description_id.as_str();
    crate::view! {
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
    }
    .render_to(sink);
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
                <span class={ElementKind::BUTTON_SECTION.default_classes()} aria-hidden="true">
                    {PreEscaped(icon.0.as_str())}
                </span>
            }
            <h2 id={heading_id} class="kxed-modal-heading">{heading}</h2>
            @if let Some(ref label) = close_label {
                {crate::sdui::close_button(
                    label.as_str(),
                    crate::sdui::Size::Md,
                    crate::sdui::CloseVariant::Subtle,
                    AttrBag::new()
                        .class(ElementKind::MODAL_CLOSE.default_classes())
                        .attr("x-on:click", CLOSE_EXPRESSION),
                )}
            }
        </div>
    }
    .render_to(sink);
}

/// 表单节点在 modal 自己的作用域下渲染：字段名前缀是 `$modal:<key>`，两个 modal 同时声明 `reason` 也各写各的 store 键。
fn write_body(
    ctx: &ClosureCtx<'_>,
    key: &str,
    body_html: &str,
    columns: Option<&str>,
    sink: &mut RenderSink<'_>,
) {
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
        <div class="kxed-modal-body" style=columns>{content}</div>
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
    preview: Option<&PreviewState>,
    sink: &mut RenderSink<'_>,
) {
    let (secondary, submit) = if let Some(preview) = preview {
        let back = Button::make(ctx.sdui("sdui-wizard-back"))
            .variant_default()
            .action(preview_back_action(action))
            .arguments(arguments.clone())
            .metadata(metadata.clone());
        let confirm = Button::make(preview.resolve_confirm_label(modal, ctx))
            .color(preview.resolve_confirm_color(modal, ctx, trigger_color))
            .action(action.to_string())
            .arguments(arguments)
            .metadata(metadata)
            .extra_attribute("data-kxed-modal-path", super::modal_open_field(key));
        (back, confirm)
    } else {
        let cancel = Button::make(modal.cancel_label.get(ctx))
            .variant_default()
            .alpine("x-on:click", CLOSE_EXPRESSION);
        let submit = Button::make(step1_submit_label(modal, ctx))
            .color(modal.resolve_color(ctx, trigger_color))
            .action(step1_submit_action(modal, action))
            .arguments(arguments)
            .metadata(metadata)
            .extra_attribute("data-kxed-modal-path", super::modal_open_field(key))
            .extra_attribute("data-livecell-validate", "true");
        (cancel, submit)
    };
    let payload = HookPayload::Overlay {
        id: Some(key),
        kind: "modal",
    };
    let content = Lazy::new(|sink: &mut RenderSink<'_>| {
        if let Some(rc) = ctx.render_ctx() {
            rc.render_hook_to(OverlayHook::ModalFooterBefore, payload, sink);
        }
        if let Some(footer) = &modal.footer {
            footer.render(ctx, sink);
        }
        secondary.render_with_context(ctx, sink);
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
