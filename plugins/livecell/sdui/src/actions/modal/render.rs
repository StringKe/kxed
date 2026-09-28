//! modal 的 HTML：对话框语义、焦点陷阱与作用域化的表单。表单节点在 `$modal:<key>`
//! 作用域下渲染，字段名因此与页面字段互不覆盖。

use super::{Modal, CLOSE_EXPRESSION};
use crate::schema::{ClosureCtx, Color, ElementKind};
use crate::{Button, Html, HtmlButton, HtmlDiv, HtmlH2, HtmlP, HtmlSpan, ToHtml};
use serde_json::Value;

/// 面板在 Alpine 作用域里的 `x-ref` 名字，打开时聚焦与焦点陷阱都靠它取到面板。
const PANEL_REF: &str = "kxedModalPanel";

/// Tab 焦点陷阱：面板内可聚焦元素首尾相接，Tab 与 Shift-Tab 都走不出对话框。
const FOCUS_TRAP: &str = "const items=[...$refs.kxedModalPanel.querySelectorAll('a[href],button:not([disabled]),textarea:not([disabled]),input:not([disabled]),select:not([disabled])')]; if (items.length) { const at=items.indexOf(document.activeElement); const next=$event.shiftKey ? (at<=0 ? items.length-1 : at-1) : (at<0||at===items.length-1 ? 0 : at+1); items[next].focus() }";

pub(super) fn render(
    modal: &Modal,
    context: &ClosureCtx<'_>,
    key: &str,
    action: &str,
    arguments: Vec<Value>,
    metadata: Value,
) -> Html {
    let token = percent_encoding::utf8_percent_encode(key, percent_encoding::NON_ALPHANUMERIC);
    let heading_id = format!("kxed-modal-{token}-heading");
    let description = modal
        .description
        .as_ref()
        .map(|description| description.get(context));
    let mut panel = HtmlDiv::new()
        .class("kxed-modal-panel")
        .role("dialog")
        .aria("modal", "true")
        .aria("labelledby", &heading_id)
        .tabindex(-1)
        .attr("x-ref", PANEL_REF)
        .attr("x-on:keydown.tab.prevent", FOCUS_TRAP);
    if description.is_some() {
        panel = panel.aria("describedby", format!("kxed-modal-{token}-description"));
    }
    panel = panel.child(header(modal, context, &heading_id));
    if let Some(error) = context.validation_error(&super::modal_scope(key)) {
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
    panel = panel
        .child(body(modal, context, key))
        .child(footer(modal, context, action, arguments, metadata));
    root(modal, context, action, panel)
}

fn header(modal: &Modal, context: &ClosureCtx<'_>, heading_id: &str) -> HtmlDiv {
    let mut header = HtmlDiv::new().class(ElementKind::MODAL_HEADER.default_classes());
    if let Some(icon) = &modal.icon {
        header = header.child(
            HtmlSpan::new()
                .class(ElementKind::ACTION_ICON.default_classes())
                .aria("hidden", "true")
                .child(icon.get(context)),
        );
    }
    header = header.child(
        HtmlH2::new()
            .id(heading_id)
            .class("kxed-modal-heading")
            .child(Html::text(&modal.heading.get(context))),
    );
    if modal.closable.get(context) {
        header = header.child(
            HtmlButton::new()
                .r#type("button")
                .class(ElementKind::MODAL_CLOSE.default_classes())
                .aria("label", modal.close_label.get(context))
                .attr("x-on:click", CLOSE_EXPRESSION)
                .child(Html::text("\u{d7}")),
        );
    }
    header
}

/// 表单节点在 modal 自己的作用域下渲染：字段名前缀是 `$modal:<key>`，
/// 两个 modal 同时声明 `reason` 也各写各的 store 键。
fn body(modal: &Modal, context: &ClosureCtx<'_>, key: &str) -> HtmlDiv {
    let scope = super::modal_scope(key);
    let form = context.for_page_scope(&scope);
    HtmlDiv::new()
        .class("kxed-modal-body")
        .child(modal.schema.get(&form).render(&form))
}

fn footer(
    modal: &Modal,
    context: &ClosureCtx<'_>,
    action: &str,
    arguments: Vec<Value>,
    metadata: Value,
) -> HtmlDiv {
    let cancel = Button::make(modal.cancel_label.get(context))
        .color(Color::Default)
        .outlined()
        .alpine("x-on:click", CLOSE_EXPRESSION);
    let submit = Button::make(modal.submit_label.get(context))
        .color(modal.color.get(context))
        .action(action.to_string())
        .arguments(arguments)
        .metadata(metadata);
    HtmlDiv::new()
        .class(ElementKind::MODAL_FOOTER.default_classes())
        .child(cancel.render_with_context(context))
        .child(submit.render_with_context(context))
}

fn root(modal: &Modal, context: &ClosureCtx<'_>, action: &str, panel: HtmlDiv) -> Html {
    let action_json = serde_json::to_string(action).expect("action name serializes");
    let mut root = HtmlDiv::new()
        .class("kxed-modal")
        .attr("x-show", "open")
        .attr("x-cloak", "")
        .attr(
            "x-on:kxed:message-completed.dot.window",
            format!("if (open && $event.detail.target === {action_json} && $event.detail.valid) {{ {CLOSE_EXPRESSION} }}"),
        )
        .child(
            HtmlDiv::new()
                .class("kxed-modal-backdrop")
                .attr("x-on:click", CLOSE_EXPRESSION),
        )
        .child(panel);
    if modal.close_on_escape.get(context) {
        root = root.attr(
            "x-on:keydown.escape.window",
            format!("if (open) {{ {CLOSE_EXPRESSION} }}"),
        );
    }
    root.to_html().with_assets(&modal.assets)
}
