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
    let items: Vec<(AttrBag, String, Option<String>)> = tabs
        .items()
        .iter()
        .map(|tab| {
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
            (item_attrs, label, tab.badge_text(&frame.ctx))
        })
        .collect();
    sink.render(crate::view! {
        <div ..&bar_attrs>
            @for (idx, (item_attrs, label, badge)) in items.iter().enumerate() key=idx {
                <a ..item_attrs>
                    <span class="kxed-table-tab-label">{label}</span>
                    @if let Some(badge) = badge {
                        <span class="kxed-table-tab-badge">{badge}</span>
                    }
                </a>
            }
        </div>
    });
}
