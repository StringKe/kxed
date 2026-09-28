//! 分页条贴在表格下方末尾侧：上一页、页码、下一页，最后是每页条数。游标地址由数据源返回，
//! 不从页码推算；只有页码模式且总数已知时才显示页码窗口。

use super::toolbar::per_page_select;
use super::Frame;
use crate::pagination::{page_items, PageItem};
use crate::schema::ElementKind;
use crate::{Html, HtmlA, HtmlButton, HtmlNav, HtmlSpan, ToHtml};

/// 页码窗口与独立 `Pagination` 同一套折叠：首尾各留一页，当前页左右各留一页，其余写成省略号。
const EDGE: u32 = 1;
const AROUND: u32 = 1;

/// 内容不足一页时不渲染分页条；声明了每页条数时只要有记录就保留，用户才能把条数改回去。
pub(super) fn render(frame: &Frame<'_>) -> Option<Html> {
    let previous = frame.state.has_previous_page();
    let next = frame.state.has_next_page();
    let size = per_page_select(frame).filter(|_| !frame.state.records().is_empty());
    if !previous && !next && size.is_none() {
        return None;
    }
    let mut nav = HtmlNav::new()
        .class(ElementKind::TABLE_PAGINATION.default_classes())
        .aria("label", frame.table.pagination.label.get(&frame.ctx));
    let current = frame.state.query().page();
    nav = nav.child(step(
        &frame.table.pagination.previous_label.get(&frame.ctx),
        frame.state.previous_url(),
        "prev",
    ));
    if let Some(total) = frame.state.total_pages() {
        for item in page_items(current, total, AROUND, EDGE) {
            nav = nav.child(match item {
                PageItem::Page(page) => page_link(frame, page, page == current),
                PageItem::Gap => gap(),
            });
        }
    }
    nav = nav.child(step(
        &frame.table.pagination.next_label.get(&frame.ctx),
        frame.state.next_url(),
        "next",
    ));
    if let Some(size) = size {
        nav = nav.child(size);
    }
    Some(nav.to_html())
}

/// 不可用的上一页与下一页渲染成 disabled 按钮而不是无 href 的链接：
/// 没有 href 的 `<a>` 不可聚焦，键盘用户会直接跳过它。
fn step(label: &str, url: Option<String>, relation: &str) -> Html {
    let Some(url) = url else {
        return HtmlButton::new()
            .class(ElementKind::TABLE_PAGE_LINK.default_classes())
            .r#type("button")
            .disabled()
            .child(Html::text(label))
            .to_html();
    };
    HtmlA::new()
        .class(ElementKind::TABLE_PAGE_LINK.default_classes())
        .href(url)
        .rel(relation)
        .data("livecell-navigate", "")
        .child(Html::text(label))
        .to_html()
}

fn page_link(frame: &Frame<'_>, page: u32, current: bool) -> Html {
    let mut link = HtmlA::new()
        .class(ElementKind::TABLE_PAGE_LINK.default_classes())
        .href(frame.state.page_url(page))
        .data("livecell-navigate", "")
        .child(Html::text(&page.to_string()));
    if current {
        link = link.aria("current", "page");
    }
    link.to_html()
}

fn gap() -> Html {
    HtmlSpan::new()
        .class(ElementKind::TABLE_PAGE_GAP.default_classes())
        .aria("hidden", "true")
        .child(Html::text("..."))
        .to_html()
}
