//! 工具栏 DOM。按声明顺序把相邻同组按钮收进一个 `trix-button-group`，
//! 并在链接按钮出现时带出 Trix 的 href 对话框，否则点击链接按钮无处输入 URL。

use super::tool::{RichTextTool, RichTextToolGroup, ToolFace};
use crate::schema::{ClosureCtx, ElementKind, SchemaComponent};
use crate::{Html, HtmlButton, HtmlDiv, HtmlElement, HtmlInput, HtmlSpan, ToHtml, Tooltip};

/// 渲染工具栏需要的已求值配置，闭包求值留在 `RichText::render_with_context`。
pub(super) struct Toolbar<'a> {
    pub id: &'a str,
    pub tools: &'a [RichTextTool],
    pub disabled: bool,
    pub link_label: String,
    pub unlink_label: String,
    pub url_label: String,
    pub url_placeholder: String,
    pub ctx: &'a ClosureCtx<'a>,
}

pub(super) fn render(toolbar: &Toolbar<'_>) -> Html {
    let mut element = HtmlElement::new("trix-toolbar")
        .id(toolbar.id)
        .class(ElementKind::RICH_TEXT_TOOLBAR.default_classes())
        .child(button_row(toolbar));
    if toolbar.tools.contains(&RichTextTool::Link) {
        element = element.child(dialogs(toolbar));
    }
    element.to_html()
}

fn button_row(toolbar: &Toolbar<'_>) -> Html {
    let mut row = HtmlDiv::new().class("trix-button-row");
    let mut index = 0;
    let mut rendered = 0;
    while index < toolbar.tools.len() {
        let group = toolbar.tools[index].group();
        let mut end = index;
        while end < toolbar.tools.len() && toolbar.tools[end].group() == group {
            end += 1;
        }
        // 撤销重做靠一段弹性留白推到工具栏右端，与 Trix 默认工具栏的排布一致。
        if group == RichTextToolGroup::History && rendered > 0 {
            row = row.child(HtmlSpan::new().class("trix-button-group-spacer"));
        }
        row = row.child(button_group(group, &toolbar.tools[index..end], toolbar));
        rendered += 1;
        index = end;
    }
    row.to_html()
}

fn button_group(group: RichTextToolGroup, tools: &[RichTextTool], toolbar: &Toolbar<'_>) -> Html {
    HtmlSpan::new()
        .class("trix-button-group")
        .data("trix-button-group", group.slug())
        .children(tools.iter().map(|tool| button(*tool, toolbar)))
        .to_html()
}

/// `tabindex="-1"` 沿用 Trix 默认工具栏：按钮不进 Tab 序，键盘操作走 `data-trix-key`
/// 声明的快捷键，Tab 因此从 label 直接落到编辑区而不是穿过十几个按钮。
fn button(tool: RichTextTool, toolbar: &Toolbar<'_>) -> Html {
    let spec = tool.spec();
    let label = toolbar.ctx.sdui(tool.label_key());
    let mut button = HtmlButton::new()
        .r#type("button")
        .class(ElementKind::RICH_TEXT_BUTTON.default_classes())
        .tabindex(-1)
        .aria("label", &label);
    button = match spec.face {
        ToolFace::Symbol(key) => button.child(Html::text(&toolbar.ctx.sdui(key))),
        ToolFace::Icon(path) => button.child(icon(path)),
    };
    if let Some(attribute) = spec.attribute {
        button = button.data("trix-attribute", attribute);
    }
    // Trix 按动作当前是否可用改写带 data-trix-action 的键的 disabled，锁定时不写动作，键才保持禁用。
    if let Some(action) = spec.action.filter(|_| !toolbar.disabled) {
        button = button.data("trix-action", action);
    }
    if let Some(key) = spec.key {
        button = button.data("trix-key", key);
    }
    if toolbar.disabled {
        button = button.disabled();
    }
    // 图标按钮的名称与其他纯图标控件一样走 SDUI Tooltip，不用原生 title；id 带工具栏 id，同页两个编辑器不撞名。
    Tooltip::html(label, button.to_html())
        .key(format!("{}-{}", toolbar.id, tool.label_key()))
        .render_schema(toolbar.ctx)
}

/// 可访问名称已在按钮的 `aria-label` 上，图标对读屏隐藏。
fn icon(path: &str) -> Html {
    HtmlElement::new("svg")
        .attr("xmlns", "http://www.w3.org/2000/svg")
        .attr("viewBox", "0 0 16 16")
        .attr("fill", "none")
        .attr("stroke", "currentColor")
        .attr("stroke-width", "1.5")
        .attr("stroke-linecap", "round")
        .attr("stroke-linejoin", "round")
        .attr("focusable", "false")
        .aria("hidden", "true")
        .child(HtmlElement::new("path").attr("d", path))
        .to_html()
}

/// Trix 按 `data-trix-dialog` 找对话框、按 `data-trix-input` 找输入框，
/// 显隐由它自己加的 `data-trix-active` 与 `<trix-toolbar>` 作用域内的默认样式驱动。
fn dialogs(toolbar: &Toolbar<'_>) -> Html {
    HtmlDiv::new()
        .class("trix-dialogs")
        .data("trix-dialogs", "")
        .child(
            HtmlDiv::new()
                .class("trix-dialog trix-dialog--link")
                .data("trix-dialog", "href")
                .data("trix-dialog-attribute", "href")
                .child(link_fields(toolbar)),
        )
        .to_html()
}

fn link_fields(toolbar: &Toolbar<'_>) -> Html {
    HtmlDiv::new()
        .class("trix-dialog__link-fields")
        .child(url_input(toolbar))
        .child(
            HtmlDiv::new()
                .class("trix-button-group")
                .child(dialog_button(&toolbar.link_label, "setAttribute"))
                .child(dialog_button(&toolbar.unlink_label, "removeAttribute")),
        )
        .to_html()
}

/// 不写 `required`：对话框输入框是表单里的普通控件，空值 required 会让浏览器
/// 在提交时拦下整个表单并报「不可聚焦」。合法性由 `data-trix-validate-href` 判定。
fn url_input(toolbar: &Toolbar<'_>) -> HtmlInput {
    HtmlInput::new()
        .class("trix-input trix-input--dialog")
        .r#type("url")
        .name("href")
        .placeholder(&toolbar.url_placeholder)
        .aria("label", &toolbar.url_label)
        .data("trix-validate-href", "")
        .data("trix-input", "")
}

fn dialog_button(label: &str, method: &'static str) -> HtmlInput {
    HtmlInput::new()
        .class("trix-button trix-button--dialog")
        .r#type("button")
        .value(label)
        .data("trix-method", method)
}
