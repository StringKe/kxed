//! 栅格查询表单：控件写草稿，「查询」并进查询；折叠项带 `hidden` 留在 DOM，生效的筛选不会消失。
//! 窄屏收成底部抽屉，开合复用 `kxedDrawer` 在前端即时生效再回传，服务端渲染不会把已打开的抽屉改回收起。
//! 完整行为见 `plugins/livecell/sdui/docs/SDUI.md` 的查询表单一节。

use super::{
    filter_layout_style, write_action_button, write_field, write_submit_button, FilterArea,
};
use crate::sdui::overlay::drawer_field;
use crate::sdui::schema::{Color, ElementKind, Variant};
use crate::sdui::table::state::FILTER_RESET;
use crate::sdui::value::boolean_state;
use crate::sdui::{push_style, AttrBag, AttrBagExt, RenderSink, RenderSsr};

const PANEL_REF: &str = "kxedDrawerPanel";
const TRIGGER_REF: &str = "kxedDrawerTrigger";
const STATE_REF: &str = "kxedDrawerState";
const OPEN_ATTRIBUTE: &str = "kxedOpen() ? 'true' : 'false'";

/// 抽屉与遮罩的进出场：起止态与过渡写在 filter-layout.css，Alpine 按这组 class 分阶段挂上。
const TRANSITION: [(&str, &str); 4] = [
    ("x-transition:enter", "kxed-query-enter"),
    ("x-transition:enter-start", "kxed-query-hidden"),
    ("x-transition:leave", "kxed-query-leave"),
    ("x-transition:leave-end", "kxed-query-hidden"),
];

/// 开合写在 `x-show` 上而不是自己绑的属性上：服务端 morph 会把绑定的属性改回渲染时的值，而 Alpine 的 `x-show` 状态 morph 会保留。宽屏下抽屉不受它管，由 CSS 常显。
/// 服务端按 store 里的开合渲染 `x-cloak`：打开期间的 morph 不会把已显示的抽屉重新盖住。
fn shown(attrs: AttrBag, open: bool) -> AttrBag {
    let attrs = attrs.attr("x-show", "kxedOpen()");
    let attrs = if open { attrs } else { attrs.attr("x-cloak", "") };
    TRANSITION
        .into_iter()
        .fold(attrs, |attrs, (name, value)| attrs.attr(name, value))
}

fn sheet_path(area: &FilterArea<'_>) -> String {
    drawer_field(&format!("{}-filters", area.state.table()))
}

fn sheet_open(area: &FilterArea<'_>) -> bool {
    boolean_state(area.ctx.get(&sheet_path(area))).unwrap_or(false)
}

pub(crate) fn render(area: &FilterArea<'_>, sink: &mut RenderSink<'_>) -> bool {
    if area.filters.is_empty() {
        return false;
    }
    push_style(sink, filter_layout_style());
    if area.trigger {
        let attrs = scope_attrs(area, AttrBag::new().class("kxed-query-filter-scope"));
        sink.buf.push_static("<div");
        attrs.write_to(sink.buf);
        sink.buf.push_static(">");
        write_scope_state(area, sink);
        trigger(area, sink);
        write_sheet(area, sink);
        sink.buf.push_static("</div>");
    } else {
        write_sheet(area, sink);
    }
    true
}

fn write_sheet(area: &FilterArea<'_>, sink: &mut RenderSink<'_>) {
    write_backdrop(area, sink);
    let open = area.state.is_filters_open();
    let collapsible = area.filters.len() > area.visible;
    let id = area.id("query-filter");
    let form_attrs = shown(
        AttrBag::new()
            .id(&id)
            .class(ElementKind::QUERY_FILTER.default_classes())
            .tabindex(-1)
            .role("search")
            .aria("label", area.text(&area.texts.label)),
        sheet_open(area),
    )
    .attr("x-ref", PANEL_REF)
    .attr("x-on:keydown.escape", "kxedEscape($event)")
    .data(
        "livecell-key",
        format!("query-filter:{}", area.state.table()),
    );
    sink.buf.push_static("<div");
    form_attrs.write_to(sink.buf);
    sink.buf.push_static(">");
    write_head(area, sink);
    for (index, filter) in area.filters.iter().enumerate() {
        let prepared = area.prepared(&**filter).drafting();
        let folded = collapsible && !open && index >= area.visible;
        let label = filter.label(&area.ctx);
        write_field(&label, folded, |s| filter.control(&prepared, s), sink);
    }
    let actions_attrs = AttrBag::new().class(ElementKind::QUERY_FILTER_ACTIONS.default_classes());
    sink.buf.push_static("<div");
    actions_attrs.write_to(sink.buf);
    sink.buf.push_static(">");
    write_action_button(
        area,
        &area.text(&area.texts.reset),
        FILTER_RESET,
        false,
        sink,
    );
    write_submit_button(area, &area.text(&area.texts.submit), sink);
    if collapsible {
        write_toggle(area, &id, open, sink);
    }
    sink.buf.push_static("</div></div>");
}

/// 窄屏抽屉的开合作用域属性。作用域元素同时包住工具条里的「筛选」按钮与抽屉本身：表格把它写在表格外壳上，独立筛选区另包一层 `display: contents` 的容器。
/// 开合存在 field store 的 `$drawer.<表名>-filters`，与 Drawer 同一份机制，重挂与 morph 之后开合原样恢复。
pub(crate) fn scope_attrs(area: &FilterArea<'_>, attrs: AttrBag) -> AttrBag {
    let path = sheet_path(area);
    let open = sheet_open(area);
    let options = serde_json::json!({"path": path, "open": open, "live": true});
    let action = serde_json::to_string(&area.state.filters_action()).expect("action serializes");
    attrs
        .attr("x-data", format!("kxedDrawer({options})"))
        .attr("x-effect", "kxedSync()")
        .attr(
            "x-on:kxed:message-completed.dot.window",
            format!("kxedCompleted($event, {action})"),
        )
}

/// 窄屏抽屉作用域内的隐藏状态 `<input>`，必须作为作用域元素的直接子元素写入。
pub(crate) fn write_scope_state(area: &FilterArea<'_>, sink: &mut RenderSink<'_>) {
    let path = sheet_path(area);
    let open = sheet_open(area);
    let attrs = AttrBag::new()
        .attr("type", "hidden")
        .attr("value", if open { "true" } else { "false" })
        .attr("x-ref", STATE_REF)
        .data("livecell-model", format!("field:{path}"))
        .data("livecell-debounce", "0");
    sink.buf.push_static("<input");
    attrs.write_to(sink.buf);
    sink.buf.push_static(">");
}

/// 窄屏工具条里的「筛选」入口，按钮上的数字是已经生效的筛选条数。宽屏下 CSS 把它收起。
pub(crate) fn trigger(area: &FilterArea<'_>, sink: &mut RenderSink<'_>) {
    push_style(sink, filter_layout_style());
    let active = area
        .filters
        .iter()
        .filter(|filter| filter.summary(&area.prepared(&***filter)).is_some())
        .count();
    let attrs = AttrBag::new()
        .class(ElementKind::BUTTON.default_classes())
        .class(Color::Default.class())
        .class("kxed-query-filter-trigger")
        .attr("type", "button")
        .aria("haspopup", "dialog")
        .aria("controls", area.id("query-filter"))
        .aria("expanded", if sheet_open(area) { "true" } else { "false" })
        .attr("x-ref", TRIGGER_REF)
        .attr("x-on:click", "kxedSet(true)")
        .attr("x-bind:aria-expanded", OPEN_ATTRIBUTE);
    sink.buf.push_static("<button");
    attrs.write_to(sink.buf);
    sink.buf.push_static(">");
    sink.buf.push_escaped(&area.text(&area.texts.label));
    if active > 0 {
        sink.buf
            .push_static("<span class=\"kxed-query-filter-count\">");
        sink.buf.push_usize(active);
        sink.buf.push_static("</span>");
    }
    sink.buf.push_static("</button>");
}

/// 抽屉标题行与关闭按钮，宽屏下 CSS 把它收起。
fn write_head(area: &FilterArea<'_>, sink: &mut RenderSink<'_>) {
    let close_attrs = AttrBag::new()
        .class("kxed-close-button")
        .class(Color::Default.class())
        .attr("type", "button")
        .aria("label", area.text(&area.texts.close))
        .attr("x-on:click", "kxedSet(false)");
    sink.buf
        .push_static("<div class=\"kxed-query-filter-head\"><span class=\"kxed-query-filter-title\">");
    sink.buf.push_escaped(&area.text(&area.texts.label));
    sink.buf.push_static("</span><button");
    close_attrs.write_to(sink.buf);
    sink.buf.push_static(">");
    crate::sdui::close_icon().render_to(sink);
    sink.buf.push_static("</button></div>");
}

/// 抽屉打开时盖住页面的遮罩，点它收起抽屉。
fn write_backdrop(area: &FilterArea<'_>, sink: &mut RenderSink<'_>) {
    let attrs = shown(AttrBag::new(), sheet_open(area))
        .class("kxed-query-filter-backdrop")
        .attr("x-on:click", "kxedSet(false)");
    sink.buf.push_static("<div");
    attrs.write_to(sink.buf);
    sink.buf.push_static("></div>");
}

/// 展开按钮写绝对的布尔值而不是切换意图，重挂回放与连点都落在同一个结论上。
fn write_toggle(area: &FilterArea<'_>, controls: &str, open: bool, sink: &mut RenderSink<'_>) {
    let label = if open {
        area.text(&area.texts.collapse)
    } else {
        area.text(&area.texts.expand)
    };
    let attrs = AttrBag::new()
        .class(ElementKind::BUTTON.default_classes())
        .class(Color::Primary.class())
        .class(Variant::Ghost.class().unwrap_or_default())
        .attr("type", "button")
        .aria("expanded", if open { "true" } else { "false" })
        .aria("controls", controls)
        .data("livecell-update", area.state.filters_open_target())
        .data("livecell-update-value", (!open).to_string());
    sink.buf.push_static("<button");
    attrs.write_to(sink.buf);
    sink.buf.push_static(">");
    sink.buf.push_escaped(&label);
    sink.buf.push_static("</button>");
}
