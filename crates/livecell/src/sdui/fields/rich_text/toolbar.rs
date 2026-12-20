//! 工具栏 DOM。按声明顺序把相邻同组按钮收进一个组；点击、按住与方向键都委托在工具栏上，按钮只带自己的 wire 名。

use super::{RichTextTool, RichTextToolGroup};
use crate::sdui::schema::{ClosureCtx, ElementKind, SchemaComponent};
use crate::sdui::{view, AttrBag, AttrBagExt, Lazy, RenderSink, RenderSsrExt, Tooltip};

/// 渲染工具栏需要的已求值配置，闭包求值留在 `RichText::render_with_context`。
pub(super) struct Toolbar<'a> {
    pub name: &'a str,
    pub tools: &'a [RichTextTool],
    pub locked: bool,
    pub ctx: &'a ClosureCtx<'a>,
}

pub(super) fn render(toolbar: &Toolbar<'_>, sink: &mut RenderSink<'_>) {
    let groups: Vec<(usize, &[RichTextTool], bool)> = toolbar
        .tools
        .chunk_by(|left, right| left.group() == right.group())
        .enumerate()
        .map(|(index, tools)| {
            // 撤销重做靠一段弹性留白推到工具栏行尾。
            let spaced = index > 0 && tools[0].group() == RichTextToolGroup::History;
            (index, tools, spaced)
        })
        .collect();
    sink.render(view! {
        <div
            class={ElementKind::RICH_TEXT_TOOLBAR.default_classes()}
            role="toolbar"
            aria-label={toolbar.ctx.sdui("sdui-richtext-toolbar")}
            aria-controls={toolbar.name}
            x-on:click="run($event)"
            x-on:mousedown="hold($event)"
            x-on:keydown="rove($event)"
        >
            @for (index, tools, spaced) in &groups key=*index {
                @if *spaced {
                    <span class="kxed-rich-text-spacer"></span>
                }
                {Lazy::new(|s| render_group(tools, *index == 0, toolbar, s))}
            }
        </div>
    });
}

fn render_group(
    tools: &[RichTextTool],
    leading: bool,
    toolbar: &Toolbar<'_>,
    sink: &mut RenderSink<'_>,
) {
    sink.render(view! {
        <span class="kxed-rich-text-group" data-kxed-richtext-group={tools[0].group().slug()}>
            {Lazy::new(|s| {
                for (index, tool) in tools.iter().enumerate() {
                    render_button(*tool, leading && index == 0, toolbar, s);
                }
            })}
        </span>
    });
}

/// 整条工具栏只有第一个按钮进 Tab 序，其余由方向键漫游到达，Tab 因此不必穿过十几个按钮才到编辑区。
fn render_button(
    tool: RichTextTool,
    tab_stop: bool,
    toolbar: &Toolbar<'_>,
    sink: &mut RenderSink<'_>,
) {
    let spec = tool.spec();
    let slug = tool.slug();
    let label = toolbar.ctx.sdui(spec.label);
    let mut attrs = AttrBag::new()
        .attr("type", "button")
        .class(ElementKind::RICH_TEXT_BUTTON.default_classes())
        .data("kxed-richtext-tool", slug)
        .aria("label", &label)
        .tabindex(if tab_stop { 0 } else { -1 });
    if spec.toggle {
        attrs = attrs.attr("x-bind:aria-pressed", format!("active.{slug}"));
    }
    let attrs = attrs
        .attr("x-bind:disabled", format!("off.{slug}"))
        .boolean("disabled", toolbar.locked);
    let button_html = view! {
        <button ..attrs>{(spec.icon)()}</button>
    }
    .render_to_string();
    // 图标按钮的名称与其他纯图标控件一样走 SDUI Tooltip，不用原生 title；key 带字段名，同页两个编辑器不撞名。
    Tooltip::raw_html(label, button_html)
        .key(format!("{}-toolbar-{}", toolbar.name, spec.label))
        .render_schema(toolbar.ctx, sink);
}
