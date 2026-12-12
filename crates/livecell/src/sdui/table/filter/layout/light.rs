//! 一行浮层筛选标签。标签显示字段名与已生效值的摘要，浮层里的控件绑到草稿，「应用」提交；单项清除与全部清除是可分享、可回退的导航链接。
//! 浮层开合与焦点是 Alpine 局部状态，与 Popover 一致，服务端只预先渲染内容。

use super::{filter_layout_style, write_field, write_submit_button, FilterArea};
use crate::sdui::overlay::DROPDOWN_TRANSITION;
use crate::sdui::schema::ElementKind;
use crate::sdui::table::filter::TableFilter;
use crate::sdui::{push_style, AttrBag, AttrBagExt, RenderSink, RenderSsr};

const PANEL_REF: &str = "kxedLightPanel";
const TRIGGER_REF: &str = "kxedLightTrigger";

pub(crate) fn render(area: &FilterArea<'_>, sink: &mut RenderSink<'_>) -> bool {
    if area.filters.is_empty() {
        return false;
    }
    push_style(sink, filter_layout_style());
    let bar_attrs = AttrBag::new()
        .class(ElementKind::LIGHT_FILTER.default_classes())
        .role("group")
        .aria("label", area.text(&area.texts.label))
        .data(
            "livecell-key",
            format!("light-filter:{}", area.state.table()),
        );
    sink.buf.push_static("<div");
    bar_attrs.write_to(sink.buf);
    sink.buf.push_static(">");
    let mut active = false;
    for (index, filter) in area.filters.iter().enumerate() {
        active |= write_item(area, index, &**filter, sink);
    }
    if active {
        let clear_attrs = AttrBag::new()
            .class(ElementKind::LINK.default_classes())
            .attr("href", area.state.clear_all_filters_url())
            .data("livecell-navigate", "");
        sink.buf.push_static("<a");
        clear_attrs.write_to(sink.buf);
        sink.buf.push_static(">");
        sink.buf.push_escaped(&area.text(&area.texts.clear_all));
        sink.buf.push_static("</a>");
    }
    sink.buf.push_static("</div>");
    true
}

/// 一个筛选标签与它的浮层。返回值表示这一维当前是否生效。
fn write_item(
    area: &FilterArea<'_>,
    index: usize,
    filter: &dyn TableFilter,
    sink: &mut RenderSink<'_>,
) -> bool {
    let applied = area.prepared(filter);
    let label = filter.label(&area.ctx);
    let summary = filter.summary(&applied);
    let panel_id = format!("{}-{index}", area.id("light-filter"));
    let clear = area.text(&area.texts.clear);

    let wrap_attrs = AttrBag::new()
        .class(ElementKind::LIGHT_FILTER_ITEM.default_classes())
        .attr(
            "x-data",
            format!("kxedDisclosure({{trigger: '{TRIGGER_REF}', panel: '{PANEL_REF}'}})"),
        )
        .attr("x-on:click.outside", "close()")
        .attr("x-on:focusout", "focusOut($event)")
        .attr("x-on:keydown.escape", "escape($event)");
    sink.buf.push_static("<div");
    wrap_attrs.write_to(sink.buf);
    sink.buf.push_static(">");

    let mut trigger_attrs = AttrBag::new()
        .class(ElementKind::LIGHT_FILTER_TRIGGER.default_classes())
        .attr("type", "button")
        .aria("controls", &panel_id)
        .aria("expanded", "false")
        .aria("haspopup", "dialog")
        .attr("x-ref", TRIGGER_REF)
        .attr("x-bind:aria-expanded", "open ? 'true' : 'false'")
        .attr("x-on:click", "toggle('first')");
    if summary.is_some() {
        trigger_attrs = trigger_attrs.data("kxed-active", "true");
    }
    sink.buf.push_static("<button");
    trigger_attrs.write_to(sink.buf);
    sink.buf
        .push_static("><span class=\"kxed-light-filter-label\">");
    sink.buf.push_escaped(&label);
    sink.buf.push_static("</span>");
    if let Some(summary) = &summary {
        sink.buf
            .push_static("<span class=\"kxed-light-filter-value\">");
        sink.buf.push_escaped(summary);
        sink.buf.push_static("</span>");
    }
    sink.buf.push_static("</button>");

    if summary.is_some() {
        let clear_attrs = AttrBag::new()
            .class("kxed-light-filter-clear")
            .aria("label", format!("{clear} {label}"))
            .data("livecell-navigate", "")
            .attr("href", applied.clear_url());
        sink.buf.push_static("<a");
        clear_attrs.write_to(sink.buf);
        sink.buf.push_static(">");
        crate::sdui::close_icon().render_to(sink);
        sink.buf.push_static("</a>");
    }

    let drafted = area.prepared(filter).drafting();
    let mut panel_attrs = AttrBag::new()
        .id(&panel_id)
        .class(ElementKind::LIGHT_FILTER_PANEL.default_classes())
        .role("dialog")
        .aria("label", &label)
        .tabindex(-1)
        .attr("x-ref", PANEL_REF)
        .attr("x-show", "open")
        .attr("x-cloak", "");
    for (name, value) in DROPDOWN_TRANSITION {
        panel_attrs = panel_attrs.attr(name, value);
    }
    sink.buf.push_static("<div");
    panel_attrs.write_to(sink.buf);
    sink.buf.push_static(">");
    write_field(&label, false, |s| filter.control(&drafted, s), sink);
    write_footer(area, &applied.clear_url(), &clear, sink);
    sink.buf.push_static("</div></div>");
    summary.is_some()
}

fn write_footer(area: &FilterArea<'_>, clear_url: &str, clear: &str, sink: &mut RenderSink<'_>) {
    let link_attrs = AttrBag::new()
        .class(ElementKind::LINK.default_classes())
        .attr("href", clear_url)
        .data("livecell-navigate", "");
    sink.buf
        .push_static("<div class=\"kxed-light-filter-footer\"><a");
    link_attrs.write_to(sink.buf);
    sink.buf.push_static(">");
    sink.buf.push_escaped(clear);
    sink.buf.push_static("</a>");
    write_submit_button(area, &area.text(&area.texts.apply), sink);
    sink.buf.push_static("</div>");
}
