//! 表格顶部筛选标签栏：每个标签渲染成可分享、可回退的导航链接，带可选角标计数。

use super::Frame;
use crate::sdui::{AttrBag, AttrBagExt, RenderSink};

pub(super) fn render(frame: &Frame<'_>, sink: &mut RenderSink<'_>) {
    let tabs = &frame.table.toolbar.tabs;
    if tabs.is_empty() {
        return;
    }
    let active_key = tabs.active(frame.state.query().tab()).map(|tab| tab.key());
    let bar_attrs = AttrBag::new()
        .class("kxed-table-tabs")
        .role("tablist")
        .aria("label", tabs.aria_label(&frame.ctx));
    sink.buf.push_static("<div");
    bar_attrs.write_to(sink.buf);
    sink.buf.push_static(">");
    for tab in tabs.items() {
        let is_active = active_key == Some(tab.key());
        let label = tab.label(&frame.ctx);
        let mut item_attrs = AttrBag::new()
            .class("kxed-table-tab")
            .role("tab")
            .aria("selected", if is_active { "true" } else { "false" })
            .attr("href", frame.state.tab_url(tab.key()))
            .data("livecell-navigate", "")
            .data("tab", tab.key());
        if is_active {
            item_attrs = item_attrs.data("kxed-active", "true");
        }
        sink.buf.push_static("<a");
        item_attrs.write_to(sink.buf);
        sink.buf
            .push_static("><span class=\"kxed-table-tab-label\">");
        sink.buf.push_escaped(&label);
        sink.buf.push_static("</span>");
        if let Some(badge) = tab.badge_text(&frame.ctx) {
            sink.buf
                .push_static("<span class=\"kxed-table-tab-badge\">");
            sink.buf.push_escaped(&badge);
            sink.buf.push_static("</span>");
        }
        sink.buf.push_static("</a>");
    }
    sink.buf.push_static("</div>");
}
