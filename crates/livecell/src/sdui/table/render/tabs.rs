//! 表格顶部筛选标签栏：每个标签渲染成可分享、可回退的导航链接，带可选角标计数。

use super::Frame;
use crate::sdui::{Html, HtmlA, HtmlDiv, HtmlSpan, ToHtml};

pub(super) fn render(frame: &Frame<'_>) -> Option<Html> {
    let tabs = &frame.table.toolbar.tabs;
    if tabs.is_empty() {
        return None;
    }
    let active_key = tabs.active(frame.state.query().tab()).map(|tab| tab.key());
    let mut bar = HtmlDiv::new()
        .class("kxed-table-tabs")
        .role("tablist")
        .aria("label", tabs.aria_label(&frame.ctx));
    for tab in tabs.items() {
        let is_active = active_key == Some(tab.key());
        let label = tab.label(&frame.ctx);
        let mut item = HtmlA::new()
            .class("kxed-table-tab")
            .role("tab")
            .aria("selected", if is_active { "true" } else { "false" })
            .href(frame.state.tab_url(tab.key()))
            .data("livecell-navigate", "")
            .data("tab", tab.key())
            .child(
                HtmlSpan::new()
                    .class("kxed-table-tab-label")
                    .child(Html::text(&label)),
            );
        if is_active {
            item = item.data("kxed-active", "true");
        }
        if let Some(badge) = tab.badge_text(&frame.ctx) {
            item = item.child(
                HtmlSpan::new()
                    .class("kxed-table-tab-badge")
                    .child(Html::text(&badge)),
            );
        }
        bar = bar.child(item);
    }
    Some(bar.to_html())
}
