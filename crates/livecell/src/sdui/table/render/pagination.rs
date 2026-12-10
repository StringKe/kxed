//! 分页条贴在表格下方末尾侧，DOM 与独立 `Pagination` 相同，固定取 sm 档：上一页、页码、下一页，最后是每页条数。游标地址由数据源返回，不从页码推算；只有页码模式且总数已知时才显示页码窗口。

use super::toolbar::per_page_select;
use super::Frame;
use crate::sdui::pagination::markup::{self, Step};
use crate::sdui::pagination::{page_items, PageItem};
use crate::sdui::schema::{ElementKind, Size};
use crate::sdui::table::query::PaginationMode;
use crate::sdui::{Html, HtmlSpan, MessageArg, ToHtml};

/// 页码窗口与独立 `Pagination` 同一套折叠：首尾各留一页，当前页左右各留一页，其余写成省略号。
const EDGE: u32 = 1;
const AROUND: u32 = 1;

pub(in crate::sdui::table::render) const SIZE: Size = Size::Sm;

/// 内容不足一页时不渲染分页条；声明了每页条数时只要有记录就保留，用户才能把条数改回去。
pub(super) fn render(frame: &Frame<'_>) -> Option<Html> {
    let previous = frame.state.previous_url();
    let next = frame.state.next_url();
    let size = per_page_select(frame).filter(|_| !frame.state.records().is_empty());
    if previous.is_none() && next.is_none() && size.is_none() {
        return None;
    }
    let texts = &frame.table.pagination;
    let mut items = vec![step(
        &texts.previous_label.get(&frame.ctx),
        previous,
        Step::Previous,
    )];
    let simple = frame.state.query().is_simple_pagination()
        || frame.table.pagination.mode == PaginationMode::Simple;
    let current = frame.state.query().page();
    if !simple {
        if let Some(total) = frame.state.total_pages() {
            for item in page_items(current, total, AROUND, EDGE) {
                items.push(match item {
                    PageItem::Page(page) => page_link(frame, page, page == current),
                    PageItem::Gap => markup::gap(),
                });
            }
        }
    }
    items.push(step(&texts.next_label.get(&frame.ctx), next, Step::Next));
    let mut nav = markup::nav(SIZE, &texts.label.get(&frame.ctx))
        .class(ElementKind::TABLE_PAGINATION.default_classes());
    if simple {
        nav = nav.data("pagination-mode", "simple");
    }
    if !simple {
        if let Some(total) = total_text(frame) {
            nav = nav.child(total);
        }
    }
    nav = nav.child(markup::list(items));
    if let Some(size) = size {
        nav = nav.child(size);
    }
    Some(nav.to_html().style(markup::pagination_style()))
}

/// 「第 a-b 条，共 n 条」：总数已知且当前页有记录时写在页码之前，读者不必翻到末页才知道有多少条。
fn total_text(frame: &Frame<'_>) -> Option<Html> {
    let total = frame.state.total_records()?;
    let shown = frame.state.records().len() as u64;
    if shown == 0 {
        return None;
    }
    let start = u64::from(frame.state.query().page().saturating_sub(1))
        * u64::from(frame.state.query().per_page())
        + 1;
    let end = start + shown - 1;
    let total = total.max(end);
    let number = |value: u64| MessageArg::Number(value as f64);
    let text = frame.ctx.sdui_with(
        "sdui-pagination-total",
        &[
            ("start", number(start)),
            ("end", number(end)),
            ("total", number(total)),
        ],
    );
    Some(
        HtmlSpan::new()
            .class("kxed-pagination-total")
            .child(Html::text(&text))
            .to_html(),
    )
}

fn step(label: &str, url: Option<String>, kind: Step) -> Html {
    let control = match url {
        Some(url) => markup::link(url, label, kind.content(), kind.relation(), false),
        None => markup::disabled(label, kind.content()),
    };
    markup::item(control)
}

fn page_link(frame: &Frame<'_>, page: u32, current: bool) -> Html {
    let label = format!("{} {page}", frame.ctx.sdui("sdui-pagination-page"));
    let text = Html::text(&page.to_string());
    markup::item(markup::link(
        frame.state.page_url(page),
        &label,
        text,
        None,
        current,
    ))
}
