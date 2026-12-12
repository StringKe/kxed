//! 工具栏 DOM。按声明顺序把相邻同组按钮收进一个 `trix-button-group`，并在链接按钮出现时带出 Trix 的 href 对话框，否则点击链接按钮无处输入 URL。

use super::tool::{RichTextTool, RichTextToolGroup};
use crate::sdui::schema::{ClosureCtx, ElementKind, SchemaComponent};
use crate::sdui::{view, AttrBag, AttrBagExt, Lazy, RenderSink, RenderSsrExt, Tooltip};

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
    let has_link = toolbar.tools.contains(&RichTextTool::Link);
    sink.render(view! {
        <trix-toolbar id={toolbar.id} class={ElementKind::RICH_TEXT_TOOLBAR.default_classes()}>
            {Lazy::new(|s| render_button_row(toolbar, s))}
            @if has_link {
                {Lazy::new(|s| render_dialogs(toolbar, s))}
            }
        </trix-toolbar>
    });
}

fn render_button_row(toolbar: &Toolbar<'_>, sink: &mut RenderSink<'_>) {
    let mut groups: Vec<(usize, RichTextToolGroup, &[RichTextTool], bool)> = Vec::new();
    let mut index = 0;
    let mut rendered = 0;
    while index < toolbar.tools.len() {
        let group = toolbar.tools[index].group();
        let mut end = index;
        while end < toolbar.tools.len() && toolbar.tools[end].group() == group {
            end += 1;
        }
        // 撤销重做靠一段弹性留白推到工具栏右端，与 Trix 默认工具栏的排布一致。
        let needs_spacer = group == RichTextToolGroup::History && rendered > 0;
        groups.push((rendered, group, &toolbar.tools[index..end], needs_spacer));
        rendered += 1;
        index = end;
    }
    sink.render(view! {
        <div class="trix-button-row">
            @for (idx, group, tools, needs_spacer) in &groups key=*idx {
                @if *needs_spacer {
                    <span class="trix-button-group-spacer"></span>
                }
                {Lazy::new(|s| render_button_group(*group, tools, toolbar, s))}
            }
        </div>
    });
}

fn render_button_group(
    group: RichTextToolGroup,
    tools: &[RichTextTool],
    toolbar: &Toolbar<'_>,
    sink: &mut RenderSink<'_>,
) {
    sink.render(view! {
        <span class="trix-button-group" data-trix-button-group={group.slug()}>
            {Lazy::new(|s| {
                for tool in tools {
                    render_button(*tool, toolbar, s);
                }
            })}
        </span>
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
    let button_html = view! {
        <button ..attrs>{(spec.icon)()}</button>
    }
    .render_to_string();
    // 图标按钮的名称与其他纯图标控件一样走 SDUI Tooltip，不用原生 title；id 带工具栏 id，同页两个编辑器不撞名。
    Tooltip::raw_html(label, button_html)
        .key(format!("{}-{}", toolbar.id, tool.label_key()))
        .render_schema(toolbar.ctx, sink);
}

/// Trix 按 `data-trix-dialog` 找对话框、按 `data-trix-input` 找输入框，显隐由它自己加的 `data-trix-active` 与 `<trix-toolbar>` 作用域内的默认样式驱动。
fn render_dialogs(toolbar: &Toolbar<'_>, sink: &mut RenderSink<'_>) {
    sink.render(view! {
        <div class="trix-dialogs" data-trix-dialogs="">
            <div class="trix-dialog trix-dialog--link" data-trix-dialog="href" data-trix-dialog-attribute="href">
                <div class="trix-dialog__link-fields">
                    <input
                        class="trix-input trix-input--dialog"
                        aria-label={&toolbar.url_label}
                        data-trix-input=""
                        data-trix-validate-href=""
                        name="href"
                        placeholder={&toolbar.url_placeholder}
                        type="url"
                    >
                    <div class="trix-button-group">
                        <input
                            class="trix-button trix-button--dialog"
                            type="button"
                            value={&toolbar.link_label}
                            data-trix-method="setAttribute"
                        >
                        <input
                            class="trix-button trix-button--dialog"
                            type="button"
                            value={&toolbar.unlink_label}
                            data-trix-method="removeAttribute"
                        >
                    </div>
                </div>
            </div>
        </div>
    });
}
