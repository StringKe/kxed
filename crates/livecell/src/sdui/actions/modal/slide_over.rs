//! Action::slide_over() 渲染：复用 `Drawer` 侧滑抽屉，保留 `$modal:<key>` 表单作用域与含表单防误触关闭。开合与居中弹窗同用 `modal_open_field` 并立即回传，服务端按同一条路径在打开时取异步选项、在成功后收起。

use super::preview::{PreviewState, preview_back_action, step1_submit_action, step1_submit_label};
use super::{Modal, is_open, modal_field, modal_open_field, modal_scope};
use crate::hooks::{HookPayload, OverlayHook};
use crate::sdui::actions::chrome::ActionChrome;
use crate::sdui::actions::scope::Scope;
use crate::sdui::schema::{ClosureCtx, Schema};
use crate::sdui::{Button, Drawer, HtmlBuffer, Lazy, RenderSink, RenderSsr, push_assets};
use serde_json::Value;

/// 弹窗作用域里的保留键：这份表单被清空过几次。非 live 字段的改动只留在浏览器，服务端不知道要改回；抽屉正文拿次数作键，清空后整块换成新节点。
pub(crate) const MODAL_RESETS: &str = "$resets";

#[allow(clippy::too_many_arguments)]
pub(super) fn render(
    modal: &Modal,
    ctx: &ClosureCtx<'_>,
    chrome: &ActionChrome,
    shortcut: Option<String>,
    hint: Option<String>,
    key: &str,
    action: &str,
    heading: &str,
    arguments: Vec<Value>,
    metadata: Value,
    sink: &mut RenderSink<'_>,
) {
    let scope_name = modal_scope(key);
    let open_path = modal_open_field(key);
    let resets = ctx
        .for_page_scope("")
        .get(&modal_field(key, MODAL_RESETS))
        .and_then(Value::as_u64)
        .unwrap_or_default();
    let preview = PreviewState::from_scope(ctx, &scope_name);
    let form_ctx = modal.form_ctx(ctx, &scope_name);
    let mut form_buf = HtmlBuffer::new();
    let mut columns = None;
    {
        let mut form_sink = RenderSink::new(&mut form_buf, sink.assets);
        if let Some(ref preview) = preview {
            preview.render_card(ctx, &scope_name, &mut form_sink);
        } else {
            let schema = modal.schema.get(&form_ctx);
            columns = schema
                .columns_style()
                .and_then(|s| s.strip_prefix("--kxed-form-cols:")?.parse::<u8>().ok());
            schema.render(&form_ctx, &mut form_sink);
        }
    }
    let form_html = form_buf.into_string();
    let backdrop_close = modal.resolve_backdrop_close(ctx, &form_html);

    let error = if preview.is_some() {
        None
    } else {
        ctx.validation_error(&scope_name)
    };
    let mut body_schema = Schema::new().raw_html(form_html);
    if let Some(cols) = columns {
        body_schema = body_schema.columns(cols);
    }

    let (secondary, submit) = if let Some(ref preview) = preview {
        let back = Button::make(ctx.sdui("sdui-wizard-back"))
            .variant_default()
            .action(preview_back_action(action))
            .arguments(arguments.clone())
            .metadata(metadata.clone());
        let confirm = Button::make(preview.resolve_confirm_label(modal, ctx))
            .color(preview.resolve_confirm_color(modal, ctx, chrome.color.get(ctx)))
            .action(action.to_string())
            .arguments(arguments)
            .metadata(metadata)
            .extra_attribute("data-kxed-modal-path", open_path.clone());
        (back, confirm)
    } else {
        let cancel = Button::make(modal.cancel_label.get(ctx))
            .variant_default()
            .alpine("x-on:click", "kxedSet(false)");
        let submit = Button::make(step1_submit_label(modal, ctx))
            .color(modal.resolve_color(ctx, chrome.color.get(ctx)))
            .action(step1_submit_action(modal, action))
            .arguments(arguments)
            .metadata(metadata)
            .extra_attribute("data-kxed-modal-path", open_path.clone())
            .extra_attribute("data-livecell-validate", "true");
        (cancel, submit)
    };
    let payload = HookPayload::Overlay {
        id: Some(key),
        kind: "modal",
    };
    let mut footer_buf = HtmlBuffer::new();
    {
        let mut footer_sink = RenderSink::new(&mut footer_buf, sink.assets);
        let footer_ctx = ctx.without_position();
        if let Some(rc) = footer_ctx.render_ctx() {
            rc.render_hook_to(OverlayHook::ModalFooterBefore, payload, &mut footer_sink);
        }
        if let Some(footer) = &modal.footer {
            footer.render(&footer_ctx, &mut footer_sink);
        }
        secondary.render_with_context(&footer_ctx, &mut footer_sink);
        submit.render_with_context(&footer_ctx, &mut footer_sink);
        if let Some(rc) = footer_ctx.render_ctx() {
            rc.render_hook_to(OverlayHook::ModalFooterAfter, payload, &mut footer_sink);
        }
    }
    let footer_html = footer_buf.into_string();

    let mut trigger_chrome = chrome.clone();
    if let Some(bindings) = shortcut {
        trigger_chrome.extra_attributes.push((
            crate::sdui::Closure::value("data-livecell-shortcut".to_string()),
            crate::sdui::Closure::value(bindings),
        ));
    }

    let mut drawer = Drawer::make(format!("action-{key}"))
        .state_path(open_path)
        .body_key(format!("drawer-body:{key}:{resets}"))
        .open(is_open(ctx, key))
        .live()
        .heading(heading.to_string())
        .placement(modal.slide_over_placement)
        .size(modal.size.get(ctx))
        .trigger_chrome(trigger_chrome)
        .close_label(modal.close_label.get(ctx))
        .close_after(action.to_string())
        .without_close_on_escape_if(!modal.close_on_escape.get(ctx))
        .without_close_on_backdrop_if(!backdrop_close)
        .schema(body_schema)
        .footer(Schema::new().raw_html(footer_html));
    if let Some(icon) = &modal.icon {
        drawer = drawer.icon(icon.clone());
    }
    if let Some(error) = error {
        drawer = drawer.error_banner(error);
    }
    if let Some(description) = &modal.description {
        drawer = drawer.description(description.get(ctx));
    }
    if !modal.closable.get(ctx) {
        drawer = drawer.without_close_button();
    }

    let backdrop_token = if backdrop_close { "true" } else { "false" };

    let write_wrapper = |sink: &mut RenderSink<'_>| {
        let content = Lazy::new(|sink: &mut RenderSink<'_>| {
            drawer.render_with_context(ctx, sink);
        });
        crate::view! {
            <div
                class="kxed-action-slide-over"
                data-kxed-slide-over="true"
                data-livecell-validate-scope=""
                data-kxed-backdrop-close={backdrop_token}
            >{content}</div>
        }
        .render_to(sink);
        push_assets(sink, &modal.assets);
    };

    if hint.is_none() {
        write_wrapper(sink);
        return;
    }
    Scope::new(None).keyboard(hint).wrap(sink, write_wrapper);
}

#[cfg(test)]
mod tests {
    use crate::sdui::actions::Action;
    use crate::sdui::{Schema, TextInput};

    fn opening_tag(html: &str, marker: &str) -> String {
        let at = html
            .find(marker)
            .unwrap_or_else(|| panic!("missing {marker} in {html}"));
        let start = html[..at].rfind('<').unwrap();
        let end = at + html[at..].find('>').unwrap();
        html[start..=end].to_string()
    }

    #[test]
    fn slide_over_validate_scope_wraps_both_body_and_footer_submit() {
        let html = Action::make("editTier")
            .label("编辑阶梯")
            .slide_over()
            .modal_schema(Schema::new().component(TextInput::make("tier").required()))
            .render_to_string();

        let outer_tag = opening_tag(&html, "class=\"kxed-action-slide-over\"");
        assert!(
            outer_tag.contains("data-livecell-validate-scope"),
            "outer slide-over container must carry validate scope: {outer_tag}"
        );

        assert!(
            !html.contains("class=\"kxed-modal-body\""),
            "slide_over must render directly inside drawer body without nested modal-body: {html}"
        );

        let body_tag = opening_tag(&html, "class=\"kxed-drawer-body\"");
        assert!(
            !body_tag.contains("data-livecell-validate-scope"),
            "drawer body must not isolate validate scope away from footer: {body_tag}"
        );

        let outer_at = html.find("class=\"kxed-action-slide-over\"").unwrap();
        let body_at = html.find("class=\"kxed-drawer-body\"").unwrap();
        let submit_at = html.find("data-livecell-validate=\"true\"").unwrap();
        assert!(
            outer_at < body_at && body_at < submit_at,
            "outer scope must enclose both body and footer submit button: {html}"
        );
        assert!(
            html.trim_end().ends_with("</div>"),
            "outer slide-over wrapper must close after drawer body and footer: {html}"
        );
    }
}
