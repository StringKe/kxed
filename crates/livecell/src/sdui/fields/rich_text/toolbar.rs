//! 工具栏 DOM。按声明顺序把相邻同组控件收进一个组；点击、按住与方向键都委托在工具栏上，控件只带自己的 wire 名。

use super::dropdown;
use super::tool::Control;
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
    let tools = controls(toolbar.tools);
    let groups: Vec<(usize, &[RichTextTool], bool)> = tools
        .chunk_by(|left, right| left.group() == right.group())
        .enumerate()
        .map(|(index, tools)| {
            // 撤销重做靠一段弹性留白推到工具栏行尾。
            let spaced = index > 0 && tools[0].group() == RichTextToolGroup::History;
            (index, tools, spaced)
        })
        .collect();
    // Esc 在捕获阶段接：下拉自己处理这个键时会停止冒泡，并把焦点还给触发键而不是编辑区。
    sink.render(view! {
        <div
            class={ElementKind::RICH_TEXT_TOOLBAR.default_classes()}
            role="toolbar"
            aria-label={toolbar.ctx.sdui("sdui-richtext-toolbar")}
            aria-controls={toolbar.name}
            x-on:click="run($event)"
            x-on:mousedown="hold($event)"
            x-on:keydown="rove($event)"
            x-on:keydown.escape.capture="leaveMenu($event)"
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

/// 两个标题级别共用一个下拉，下拉出现在先声明的那个标题的位置。
fn controls(tools: &[RichTextTool]) -> Vec<RichTextTool> {
    let mut merged = false;
    let mut controls = tools.to_vec();
    controls.retain(|tool| {
        tool.group() != RichTextToolGroup::Heading || !std::mem::replace(&mut merged, true)
    });
    controls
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
                    render_control(*tool, leading && index == 0, toolbar, s);
                }
            })}
        </span>
    });
}

fn render_control(
    tool: RichTextTool,
    tab_stop: bool,
    toolbar: &Toolbar<'_>,
    sink: &mut RenderSink<'_>,
) {
    let spec = tool.spec();
    let slug = tool.slug();
    let (icon, toggle) = match spec.control {
        Control::Heading => return dropdown::render_headings(tab_stop, toolbar, sink),
        Control::Presets(icon, values) => {
            return dropdown::render_presets(tool, icon(), values, tab_stop, toolbar, sink)
        }
        Control::Toggle(icon) => (icon, true),
        Control::Command(icon) => (icon, false),
    };
    let label = toolbar.ctx.sdui(spec.label);
    let mut attrs = control_attrs(slug, tab_stop, toolbar)
        .attr("type", "button")
        .aria("label", &label);
    if toggle {
        attrs = attrs.attr("x-bind:aria-pressed", format!("active.{slug}"));
    }
    let button = view! { <button ..attrs>{icon()}</button> }.render_to_string();
    render_described(&label, button, slug, toolbar, sink);
}

/// 按钮与下拉触发键共用的属性。整条工具栏只有第一个控件进 Tab 序，其余由方向键漫游到达，Tab 因此不必穿过二十几个控件才到编辑区。
pub(super) fn control_attrs(slug: &str, tab_stop: bool, toolbar: &Toolbar<'_>) -> AttrBag {
    AttrBag::new()
        .class(ElementKind::RICH_TEXT_BUTTON.default_classes())
        .data("kxed-richtext-tool", slug)
        .tabindex(if tab_stop { 0 } else { -1 })
        .attr("x-bind:disabled", format!("off.{slug}"))
        .boolean("disabled", toolbar.locked)
}

/// 控件的名称与其他纯图标控件一样走 SDUI Tooltip，不用原生 title；key 带字段名，同页两个编辑器不撞名。
pub(super) fn render_described(
    label: &str,
    button: String,
    slug: &str,
    toolbar: &Toolbar<'_>,
    sink: &mut RenderSink<'_>,
) {
    Tooltip::raw_html(label.to_owned(), button)
        .key(format!("{}-toolbar-{slug}", toolbar.name))
        .render_schema(toolbar.ctx, sink);
}
