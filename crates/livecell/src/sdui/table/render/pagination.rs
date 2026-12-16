//! 分页条贴在表格下方末尾侧，DOM 与独立 `Pagination` 相同，固定取 sm 档：上一页、页码、下一页，最后是每页条数。游标地址由数据源返回，不从页码推算；只有页码模式且总数已知时才显示页码窗口。

use super::toolbar::per_page_select;
use super::Frame;
use crate::sdui::pagination::markup::{self, Step};
use crate::sdui::pagination::{page_items, PageItem};
use crate::sdui::schema::{ElementKind, Size};
use crate::sdui::table::query::PaginationMode;
use crate::sdui::{push_style, AttrBagExt, MessageArg, RenderSink};

/// 页码窗口与独立 `Pagination` 同一套折叠：首尾各留一页，当前页左右各留一页，其余写成省略号。
const EDGE: u32 = 1;
const AROUND: u32 = 1;

pub(in crate::sdui::table::render) const SIZE: Size = Size::Xs;

/// 内容不足一页时不渲染分页条；声明了每页条数时只要有记录就保留，用户才能把条数改回去。
pub(super) fn render(frame: &Frame<'_>, sink: &mut RenderSink<'_>) {
    let previous = frame.state.previous_url();
    let next = frame.state.next_url();
    let has_size =
        !frame.table.toolbar.per_page_options.is_empty() && !frame.state.records().is_empty();
    if previous.is_none() && next.is_none() && !has_size {
        return;
    }
    let texts = &frame.table.pagination;
    let simple = frame.state.query().is_simple_pagination()
        || frame.table.pagination.mode == PaginationMode::Simple;
    let current = frame.state.query().page();
    let mut nav_attrs = markup::nav_attrs(SIZE, &texts.label.get(&frame.ctx))
        .class(ElementKind::TABLE_PAGINATION.default_classes());
    if simple {
        nav_attrs = nav_attrs.data("pagination-mode", "simple");
    }
    let body = crate::Lazy::new(|s: &mut RenderSink<'_>| {
        if !simple {
            total_text(frame, s);
        }
        markup::render_list(s, |inner| {
            step(
                &texts.previous_label.get(&frame.ctx),
                previous.as_deref(),
                Step::Previous,
                inner,
            );
            if simple && !frame.state.query().uses_cursor() {
                page_link(frame, current, true, inner);
            }
            if !simple {
                if let Some(total) = frame.state.total_pages() {
                    for item in page_items(current, total, AROUND, EDGE) {
                        match item {
                            PageItem::Page(page) => page_link(frame, page, page == current, inner),
                            PageItem::Gap => markup::render_gap(inner),
                        }
                    }
                }
            }
            step(
                &texts.next_label.get(&frame.ctx),
                next.as_deref(),
                Step::Next,
                inner,
            );
        });
        if has_size {
            per_page_select(frame, s);
        }
    });
    sink.render(crate::view! {
        <nav ..&nav_attrs>{&body}</nav>
    });
    push_style(sink, markup::pagination_style());
}

/// 「第 a-b 条，共 n 条」：总数已知且当前页有记录时写在页码之前，读者不必翻到末页才知道有多少条。
fn total_text(frame: &Frame<'_>, sink: &mut RenderSink<'_>) {
    let Some(total) = frame.state.total_records() else {
        return;
    };
    let shown = frame.state.records().len() as u64;
    if shown == 0 {
        return;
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
    sink.render(crate::view! {
        <span class="kxed-pagination-total">{&text}</span>
    });
}

fn step(label: &str, url: Option<&str>, kind: Step, sink: &mut RenderSink<'_>) {
    markup::render_item(sink, |s| match url {
        Some(url) => markup::render_link(url, label, kind.content(), kind.relation(), false, s),
        None => markup::render_disabled(label, kind.content(), s),
    });
}

fn page_link(frame: &Frame<'_>, page: u32, current: bool, sink: &mut RenderSink<'_>) {
    let label = format!("{} {page}", frame.ctx.sdui("sdui-pagination-page"));
    let href = frame.state.page_url(page);
    markup::render_item(sink, |s| {
        markup::render_link(&href, &label, page.to_string(), None, current, s);
    });
}
