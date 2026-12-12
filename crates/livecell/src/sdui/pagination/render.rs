//! 分页的 DOM：`<nav>` 里是总数文案、页码列表与每页条数下拉。事件模式下页码是带结构化调用的按钮，URL 模式下是 `data-livecell-navigate` 链接，浏览器回退、新标签打开与复制地址都落回同一页。

use super::component::Pagination;
use super::markup::{self, Step};
use super::range::{page_items, PageItem};
use crate::sdui::fields::select_panel::simple::{SimpleOption, SimpleSelect};
use crate::sdui::schema::ClosureCtx;
use crate::sdui::{push_assets, push_style, AttrBagExt, RenderSink, RenderSsr};
use serde_json::json;

pub(super) fn render(pagination: &Pagination, ctx: &ClosureCtx<'_>, sink: &mut RenderSink<'_>) {
    let state = &pagination.state;
    let pages = state.total_pages();
    if pagination.hidden_on_single_page && pages <= 1 {
        return;
    }
    let mut nav = markup::nav_attrs(pagination.size.get(ctx), &pagination.texts.label.get(ctx))
        .data("livecell-key", format!("pagination:{}", state.name()));
    if pagination.simple {
        nav = nav.class("kxed-pagination-simple");
    }
    if state.is_disabled() {
        nav = nav.data("disabled", "");
    }
    sink.buf.push_static("<nav");
    nav.write_to(sink.buf);
    sink.buf.push_static(">");
    if pagination.total_count {
        render_total(pagination, ctx, pages, sink);
    }
    render_list(pagination, ctx, pages, sink);
    render_size_changer(pagination, ctx, sink);
    sink.buf.push_static("</nav>");
    push_style(sink, markup::pagination_style());
    push_assets(sink, &pagination.assets);
}

fn render_total(
    pagination: &Pagination,
    ctx: &ClosureCtx<'_>,
    pages: u32,
    sink: &mut RenderSink<'_>,
) {
    let state = &pagination.state;
    let (start, end) = state.range();
    let root = json!({
        "total": state.total().unwrap_or(0),
        "start": start,
        "end": end,
        "page": state.page(),
        "pages": pages,
    });
    let text = pagination.texts.total.get(&ctx.for_record(&root));
    sink.buf
        .push_static("<span class=\"kxed-pagination-total\">");
    sink.buf.push_escaped(&text);
    sink.buf.push_static("</span>");
}

fn render_list(
    pagination: &Pagination,
    ctx: &ClosureCtx<'_>,
    pages: u32,
    sink: &mut RenderSink<'_>,
) {
    let state = &pagination.state;
    let current = state.page();
    markup::render_list(sink, |sink| {
        if pagination.edges {
            render_step(
                pagination,
                ctx,
                Step::First,
                (current > 1).then_some(1),
                sink,
            );
        }
        if pagination.controls {
            let previous = state.has_previous().then(|| current - 1);
            render_step(pagination, ctx, Step::Previous, previous, sink);
        }
        if pagination.simple {
            markup::render_simple_pager(&format!("{current} / {pages}"), sink);
        } else {
            for item in page_items(current, pages, pagination.siblings, pagination.boundaries) {
                match item {
                    PageItem::Page(page) => {
                        render_page_item(pagination, ctx, page, page == current, sink);
                    }
                    PageItem::Gap => markup::render_gap(sink),
                }
            }
        }
        if pagination.controls {
            let next = state.has_next().then(|| current + 1);
            render_step(pagination, ctx, Step::Next, next, sink);
        }
        if pagination.edges {
            render_step(
                pagination,
                ctx,
                Step::Last,
                (current < pages).then_some(pages),
                sink,
            );
        }
    });
}

fn render_step(
    pagination: &Pagination,
    ctx: &ClosureCtx<'_>,
    kind: Step,
    target: Option<u32>,
    sink: &mut RenderSink<'_>,
) {
    let texts = &pagination.texts;
    let label = match kind {
        Step::First => texts.first.get(ctx),
        Step::Previous => texts.previous.get(ctx),
        Step::Next => texts.next.get(ctx),
        Step::Last => texts.last.get(ctx),
    };
    markup::render_item(sink, |sink| {
        render_link(
            pagination,
            target,
            kind.relation(),
            &label,
            kind.content(),
            false,
            sink,
        );
    });
}

fn render_page_item(
    pagination: &Pagination,
    ctx: &ClosureCtx<'_>,
    page: u32,
    current: bool,
    sink: &mut RenderSink<'_>,
) {
    let label = format!("{} {page}", pagination.texts.page.get(ctx));
    markup::render_item(sink, |sink| {
        render_link(pagination, Some(page), None, &label, page, current, sink);
    });
}

/// 当前页不带动作，禁用或无处可去的控件渲染成 disabled 按钮。
fn render_link(
    pagination: &Pagination,
    target: Option<u32>,
    relation: Option<&str>,
    label: &str,
    content: impl RenderSsr,
    current: bool,
    sink: &mut RenderSink<'_>,
) {
    let state = &pagination.state;
    let reachable = target.filter(|_| !state.is_disabled());
    if state.uses_url() {
        if let Some(page) = reachable {
            markup::render_link(
                &state.page_url(page),
                label,
                content,
                relation,
                current,
                sink,
            );
            return;
        }
    }
    sink.buf.push_static("<button class=\"");
    sink.buf
        .push_attr_escaped(super::PAGINATION_ITEM.default_classes());
    sink.buf.push_static("\"");
    if current {
        sink.buf.push_static(" aria-current=\"page\"");
    }
    sink.buf.push_static(" aria-label=\"");
    sink.buf.push_attr_escaped(label);
    sink.buf.push_static("\"");
    if current {
        if state.is_disabled() {
            sink.buf.push_static(" disabled");
        }
    } else {
        match reachable {
            Some(page) => {
                sink.buf.push_static(" data-livecell-click=\"");
                sink.buf.push_attr_escaped(&state.page_action());
                sink.buf.push_static("\" data-livecell-params=\"[");
                sink.buf.push_u64(u64::from(page));
                sink.buf.push_static("]\"");
            }
            None => {
                sink.buf.push_static(" disabled");
            }
        }
    }
    sink.buf.push_static(" type=\"button\">");
    content.render_to(sink);
    sink.buf.push_static("</button>");
}

/// 条数下拉立即回传，不做静默；选项只来自状态声明的可选条数，服务端按同一份列表复核。
fn render_size_changer(
    pagination: &Pagination,
    ctx: &ClosureCtx<'_>,
    sink: &mut RenderSink<'_>,
) {
    let state = &pagination.state;
    let options = state.per_page_choices();
    if pagination.simple || !pagination.size_changer || options.is_empty() {
        return;
    }
    let label = pagination.texts.per_page.get(ctx);
    let unit = pagination.texts.per_page_unit.get(ctx);
    let choices = options.iter().map(|option| {
        let value = option.to_string();
        SimpleOption::new(value.clone(), format!("{value} {unit}"))
    });
    let select = SimpleSelect::new(label, state.per_page().to_string())
        .model(state.per_page_target())
        .disabled_if(state.is_disabled())
        .options(choices);
    markup::render_size_select(select, pagination.size.get(ctx), sink);
}
