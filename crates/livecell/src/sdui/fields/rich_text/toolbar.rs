//! 工具栏 DOM。按声明顺序把相邻同组按钮收进一个 `trix-button-group`，并在链接按钮出现时带出 Trix 的 href 对话框，否则点击链接按钮无处输入 URL。

use super::tool::{RichTextTool, RichTextToolGroup};
use crate::sdui::schema::{ClosureCtx, ElementKind, SchemaComponent};
use crate::sdui::{
    render_to_string, write_el, write_void_el, AttrBag, AttrBagExt, RenderSink, RenderSsr, Tooltip,
};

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

pub(super) fn render(toolbar: &Toolbar<'_>, sink: &mut RenderSink<'_>) {
    let attrs = AttrBag::new()
        .id(toolbar.id)
        .class(ElementKind::RICH_TEXT_TOOLBAR.default_classes());
    write_el(sink, "trix-toolbar", &attrs, |s| {
        render_button_row(toolbar, s);
        if toolbar.tools.contains(&RichTextTool::Link) {
            render_dialogs(toolbar, s);
        }
    });
}

fn render_button_row(toolbar: &Toolbar<'_>, sink: &mut RenderSink<'_>) {
    let row_attrs = AttrBag::new().class("trix-button-row");
    let spacer_attrs = AttrBag::new().class("trix-button-group-spacer");
    write_el(sink, "div", &row_attrs, |s| {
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
                write_el(s, "span", &spacer_attrs, |_| {});
            }
            render_button_group(group, &toolbar.tools[index..end], toolbar, s);
            rendered += 1;
            index = end;
        }
    });
}

fn render_button_group(
    group: RichTextToolGroup,
    tools: &[RichTextTool],
    toolbar: &Toolbar<'_>,
    sink: &mut RenderSink<'_>,
) {
    let attrs = AttrBag::new()
        .class("trix-button-group")
        .data("trix-button-group", group.slug());
    write_el(sink, "span", &attrs, |s| {
        for tool in tools {
            render_button(*tool, toolbar, s);
        }
    });
}

/// `tabindex="-1"` 沿用 Trix 默认工具栏：按钮不进 Tab 序，键盘操作走 `data-trix-key` 声明的快捷键，Tab 因此从 label 直接落到编辑区而不是穿过十几个按钮。
fn render_button(tool: RichTextTool, toolbar: &Toolbar<'_>, sink: &mut RenderSink<'_>) {
    let spec = tool.spec();
    let label = toolbar.ctx.sdui(tool.label_key());
    let mut attrs = AttrBag::new()
        .class(ElementKind::RICH_TEXT_BUTTON.default_classes())
        .tabindex(-1)
        .aria("label", &label);
    // Trix 按动作当前是否可用改写带 data-trix-action 的键的 disabled，锁定时不写动作，键才保持禁用。
    if let Some(action) = spec.action.filter(|_| !toolbar.disabled) {
        attrs = attrs.data("trix-action", action);
    }
    if let Some(attribute) = spec.attribute {
        attrs = attrs.data("trix-attribute", attribute);
    }
    if let Some(key) = spec.key {
        attrs = attrs.data("trix-key", key);
    }
    if toolbar.disabled {
        attrs = attrs.boolean("disabled", true);
    }
    attrs = attrs.attr("type", "button");
    let button_html = render_to_string(|s| {
        write_el(s, "button", &attrs, |s| {
            (spec.icon)().render_to(s);
        });
    });
    // 图标按钮的名称与其他纯图标控件一样走 SDUI Tooltip，不用原生 title；id 带工具栏 id，同页两个编辑器不撞名。
    Tooltip::raw_html(label, button_html)
        .key(format!("{}-{}", toolbar.id, tool.label_key()))
        .render_schema(toolbar.ctx, sink);
}

/// Trix 按 `data-trix-dialog` 找对话框、按 `data-trix-input` 找输入框，显隐由它自己加的 `data-trix-active` 与 `<trix-toolbar>` 作用域内的默认样式驱动。
fn render_dialogs(toolbar: &Toolbar<'_>, sink: &mut RenderSink<'_>) {
    let dialogs_attrs = AttrBag::new()
        .class("trix-dialogs")
        .data("trix-dialogs", "");
    let link_dialog_attrs = AttrBag::new()
        .class("trix-dialog trix-dialog--link")
        .data("trix-dialog", "href")
        .data("trix-dialog-attribute", "href");
    write_el(sink, "div", &dialogs_attrs, |s| {
        write_el(s, "div", &link_dialog_attrs, |s| {
            render_link_fields(toolbar, s);
        });
    });
}

fn render_link_fields(toolbar: &Toolbar<'_>, sink: &mut RenderSink<'_>) {
    let fields_attrs = AttrBag::new().class("trix-dialog__link-fields");
    let group_attrs = AttrBag::new().class("trix-button-group");
    write_el(sink, "div", &fields_attrs, |s| {
        render_url_input(toolbar, s);
        write_el(s, "div", &group_attrs, |s| {
            render_dialog_button(&toolbar.link_label, "setAttribute", s);
            render_dialog_button(&toolbar.unlink_label, "removeAttribute", s);
        });
    });
}

/// 不写 `required`：对话框输入框是表单里的普通控件，空值 required 会让浏览器在提交时拦下整个表单并报「不可聚焦」。合法性由 `data-trix-validate-href` 判定。
fn render_url_input(toolbar: &Toolbar<'_>, sink: &mut RenderSink<'_>) {
    let attrs = AttrBag::new()
        .class("trix-input trix-input--dialog")
        .aria("label", &toolbar.url_label)
        .data("trix-input", "")
        .data("trix-validate-href", "")
        .name("href")
        .attr("placeholder", &toolbar.url_placeholder)
        .attr("type", "url");
    write_void_el(sink.buf, "input", &attrs);
}

fn render_dialog_button(label: &str, method: &'static str, sink: &mut RenderSink<'_>) {
    let attrs = AttrBag::new()
        .class("trix-button trix-button--dialog")
        .attr("type", "button")
        .attr("value", label)
        .data("trix-method", method);
    write_void_el(sink.buf, "input", &attrs);
}
