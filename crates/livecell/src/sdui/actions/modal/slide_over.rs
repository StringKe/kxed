//! Action::slide_over() 渲染：复用 `Drawer` 侧滑抽屉，保留 `$modal:<key>` 表单作用域与含表单防误触关闭。

use super::{modal_scope, Modal};
use crate::sdui::actions::chrome::ActionChrome;
use crate::sdui::actions::scope::Scope;
use crate::sdui::schema::{ClosureCtx, Color, Schema, SchemaComponent};
use crate::sdui::{Button, Drawer, Html, HtmlDiv, HtmlP, ToHtml};
use serde_json::Value;

struct RawFragment(Html);

impl SchemaComponent for RawFragment {
    fn render_schema(&self, _ctx: &ClosureCtx<'_>) -> Html {
        self.0.clone()
    }
}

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
) -> Html {
    let scope_name = modal_scope(key);
    let form_ctx = ctx.for_page_scope(&scope_name);
    let form_html = modal.schema.get(&form_ctx).render(&form_ctx);
    let backdrop_close = modal.resolve_backdrop_close(ctx, form_html.rendered());

    let mut body_box = HtmlDiv::new().class("kxed-modal-body");
    if let Some(error) = ctx.validation_error(&scope_name) {
        body_box = body_box.child(
            HtmlP::new()
                .class("kxed-modal-error")
                .role("alert")
                .child(Html::text(error)),
        );
    }
    let body_html = body_box.child(form_html).to_html();

    let cancel = Button::make(modal.cancel_label.get(ctx))
        .color(Color::Default)
        .outlined()
        .alpine("x-on:click", "kxedSet(false)");
    let submit = Button::make(modal.submit_label.get(ctx))
        .color(modal.resolve_color(ctx, chrome.color.get(ctx)))
        .action(action.to_string())
        .arguments(arguments)
        .metadata(metadata)
        .extra_attribute("data-livecell-validate", "true");
    let footer_html = Html::fragment([
        cancel.render_with_context(ctx),
        submit.render_with_context(ctx),
    ]);

    let mut trigger_chrome = chrome.clone();
    if let Some(bindings) = shortcut {
        trigger_chrome.extra_attributes.push((
            crate::sdui::Closure::value("data-livecell-shortcut".to_string()),
            crate::sdui::Closure::value(bindings),
        ));
    }

    let mut drawer = Drawer::make(format!("action-{key}"))
        .heading(heading.to_string())
        .placement(modal.slide_over_placement)
        .size(modal.size.get(ctx))
        .trigger_chrome(trigger_chrome)
        .close_label(modal.close_label.get(ctx))
        .close_after(action.to_string())
        .without_close_on_escape_if(!modal.close_on_escape.get(ctx))
        .without_close_on_backdrop_if(!backdrop_close)
        .schema(Schema::new().component(RawFragment(body_html)))
        .footer(Schema::new().component(RawFragment(footer_html)));
    if let Some(description) = &modal.description {
        drawer = drawer.description(description.get(ctx));
    }
    if !modal.closable.get(ctx) {
        drawer = drawer.without_close_button();
    }

    let rendered = HtmlDiv::new()
        .class("kxed-action-slide-over")
        .data("kxed-slide-over", "true")
        .data("livecell-validate-scope", "")
        .data(
            "kxed-backdrop-close",
            if backdrop_close { "true" } else { "false" },
        )
        .child(drawer.render_schema(ctx))
        .to_html()
        .with_assets(&modal.assets);
    if hint.is_none() {
        return rendered;
    }
    Scope::new(None).keyboard(hint).wrap(rendered)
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
            .render()
            .into_string();

        let outer_tag = opening_tag(&html, "class=\"kxed-action-slide-over\"");
        assert!(
            outer_tag.contains("data-livecell-validate-scope"),
            "outer slide-over container must carry validate scope: {outer_tag}"
        );

        let body_tag = opening_tag(&html, "class=\"kxed-modal-body\"");
        assert!(
            !body_tag.contains("data-livecell-validate-scope"),
            "modal body must not isolate validate scope away from footer: {body_tag}"
        );

        let outer_at = html.find("class=\"kxed-action-slide-over\"").unwrap();
        let body_at = html.find("class=\"kxed-modal-body\"").unwrap();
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
