//! 分页条：上一页、页码窗口与下一页。总数已知时渲染页码，游标式数据源只知道
//! 「后面还有」，这时只渲染上一页与下一页。

use super::Frame;
use crate::schema::ElementKind;
use crate::{Html, HtmlA, HtmlButton, HtmlNav, HtmlSpan, ToHtml};
use std::collections::BTreeSet;

/// 页码窗口：首尾各留一页，当前页左右各留一页，中间的缺口写成省略号。
const EDGE: u32 = 1;
const AROUND: u32 = 1;

pub(super) fn render(frame: &Frame<'_>) -> Option<Html> {
    let previous = frame.state.has_previous_page();
    let next = frame.state.has_next_page();
    if !previous && !next {
        return None;
    }
    let mut nav = HtmlNav::new()
        .class(ElementKind::TABLE_PAGINATION.default_classes())
        .aria("label", frame.table.pagination.label.get(&frame.ctx));
    let current = frame.state.query().page();
    nav = nav.child(step(
        frame,
        &frame.table.pagination.previous_label.get(&frame.ctx),
        current.saturating_sub(1).max(1),
        previous,
        "prev",
    ));
    if let Some(total) = frame.state.total_pages() {
        for page in window(current, total) {
            nav = nav.child(match page {
                Some(page) => page_link(frame, page, page == current),
                None => gap(),
            });
        }
    }
    nav = nav.child(step(
        frame,
        &frame.table.pagination.next_label.get(&frame.ctx),
        current.saturating_add(1),
        next,
        "next",
    ));
    Some(nav.to_html())
}

/// 不可用的上一页与下一页渲染成 disabled 按钮而不是无 href 的链接：
/// 没有 href 的 `<a>` 不可聚焦，键盘用户会直接跳过它。
fn step(frame: &Frame<'_>, label: &str, page: u32, enabled: bool, relation: &str) -> Html {
    if !enabled {
        return HtmlButton::new()
            .class(ElementKind::TABLE_PAGE_LINK.default_classes())
            .r#type("button")
            .disabled()
            .child(Html::text(label))
            .to_html();
    }
    HtmlA::new()
        .class(ElementKind::TABLE_PAGE_LINK.default_classes())
        .href(frame.state.page_url(page))
        .rel(relation)
        .data("livewire-navigate", "")
        .child(Html::text(label))
        .to_html()
}

fn page_link(frame: &Frame<'_>, page: u32, current: bool) -> Html {
    let mut link = HtmlA::new()
        .class(ElementKind::TABLE_PAGE_LINK.default_classes())
        .href(frame.state.page_url(page))
        .data("livewire-navigate", "")
        .child(Html::text(&page.to_string()));
    if current {
        link = link.aria("current", "page");
    }
    link.to_html()
}

fn gap() -> Html {
    HtmlSpan::new()
        .aria("hidden", "true")
        .child(Html::text("..."))
        .to_html()
}

fn window(current: u32, total: u32) -> Vec<Option<u32>> {
    let mut pages: BTreeSet<u32> = BTreeSet::new();
    for page in 1..=EDGE.min(total) {
        pages.insert(page);
    }
    for page in total.saturating_sub(EDGE - 1).max(1)..=total {
        pages.insert(page);
    }
    let low = current.saturating_sub(AROUND).max(1);
    for page in low..=current.saturating_add(AROUND).min(total) {
        pages.insert(page);
    }
    let mut sequence = Vec::new();
    let mut previous = 0;
    for page in pages {
        if page > previous + 1 {
            sequence.push(None);
        }
        sequence.push(Some(page));
        previous = page;
    }
    sequence
}
