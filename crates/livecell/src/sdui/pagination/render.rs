//! 分页的 DOM：`<nav>` 里是总数文案、页码列表与每页条数下拉。事件模式下页码是带结构化调用的按钮，URL 模式下是 `data-livecell-navigate` 链接，浏览器回退、新标签打开与复制地址都落回同一页。

use super::component::Pagination;
use super::markup::{self, Step};
use super::range::{page_items, PageItem};
use crate::sdui::schema::ClosureCtx;
use crate::sdui::{Html, HtmlOption, HtmlSelect, HtmlSpan, ToHtml};
use serde_json::json;

pub(super) fn render(pagination: &Pagination, ctx: &ClosureCtx<'_>) -> Html {
    let state = &pagination.state;
    let pages = state.total_pages();
    if pagination.hidden_on_single_page && pages <= 1 {
        return Html::default();
    }
    let mut nav = markup::nav(pagination.size.get(ctx), &pagination.texts.label.get(ctx))
        .data("livecell-key", format!("pagination:{}", state.name()));
    if pagination.simple {
        nav = nav.class("kxed-pagination-simple");
    }
    if state.is_disabled() {
        nav = nav.data("disabled", "");
    }
    if pagination.total_count {
        nav = nav.child(total(pagination, ctx, pages));
    }
    nav = nav.child(list(pagination, ctx, pages));
    if let Some(select) = size_changer(pagination, ctx) {
        nav = nav.child(select);
    }
    nav.to_html()
        .style(markup::pagination_style())
        .with_assets(&pagination.assets)
}

fn total(pagination: &Pagination, ctx: &ClosureCtx<'_>, pages: u32) -> Html {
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
    HtmlSpan::new()
        .class("kxed-pagination-total")
        .child(Html::text(&text))
        .to_html()
}

fn list(pagination: &Pagination, ctx: &ClosureCtx<'_>, pages: u32) -> Html {
    let state = &pagination.state;
    let current = state.page();
    let mut items: Vec<Html> = Vec::new();
    if pagination.edges {
        items.push(step(
            pagination,
            ctx,
            Step::First,
            (current > 1).then_some(1),
        ));
    }
    if pagination.controls {
        let previous = state.has_previous().then(|| current - 1);
        items.push(step(pagination, ctx, Step::Previous, previous));
    }
    if pagination.simple {
        items.push(markup::simple_pager(&format!("{current} / {pages}")));
    } else {
        for item in page_items(current, pages, pagination.siblings, pagination.boundaries) {
            items.push(match item {
                PageItem::Page(page) => page_item(pagination, ctx, page, page == current),
                PageItem::Gap => markup::gap(),
            });
        }
    }
    if pagination.controls {
        let next = state.has_next().then(|| current + 1);
        items.push(step(pagination, ctx, Step::Next, next));
    }
    if pagination.edges {
        items.push(step(
            pagination,
            ctx,
            Step::Last,
            (current < pages).then_some(pages),
        ));
    }
    markup::list(items)
}

fn step(pagination: &Pagination, ctx: &ClosureCtx<'_>, kind: Step, target: Option<u32>) -> Html {
    let texts = &pagination.texts;
    let label = match kind {
        Step::First => texts.first.get(ctx),
        Step::Previous => texts.previous.get(ctx),
        Step::Next => texts.next.get(ctx),
        Step::Last => texts.last.get(ctx),
    };
    let control = link(
        pagination,
        target,
        kind.relation(),
        &label,
        kind.content(),
        false,
    );
    markup::item(control)
}

fn page_item(pagination: &Pagination, ctx: &ClosureCtx<'_>, page: u32, current: bool) -> Html {
    let label = format!("{} {page}", pagination.texts.page.get(ctx));
    let text = Html::text(&page.to_string());
    markup::item(link(pagination, Some(page), None, &label, text, current))
}

/// 当前页不带动作，禁用或无处可去的控件渲染成 disabled 按钮。
fn link(
    pagination: &Pagination,
    target: Option<u32>,
    relation: Option<&str>,
    label: &str,
    content: Html,
    current: bool,
) -> Html {
    let state = &pagination.state;
    let reachable = target.filter(|_| !state.is_disabled());
    if state.uses_url() {
        if let Some(page) = reachable {
            return markup::link(state.page_url(page), label, content, relation, current);
        }
    }
    let mut button = markup::button(label, content);
    if current {
        button = button.aria("current", "page");
        if state.is_disabled() {
            button = button.disabled();
        }
        return button.to_html();
    }
    match reachable {
        Some(page) => button
            .data("livecell-click", state.page_action())
            .data("livecell-params", format!("[{page}]"))
            .to_html(),
        None => button.disabled().to_html(),
    }
}

/// 条数下拉立即回传，不做静默；选项只来自状态声明的可选条数，服务端按同一份列表复核。
fn size_changer(pagination: &Pagination, ctx: &ClosureCtx<'_>) -> Option<Html> {
    let state = &pagination.state;
    let options = state.per_page_choices();
    if pagination.simple || !pagination.size_changer || options.is_empty() {
        return None;
    }
    let label = pagination.texts.per_page.get(ctx);
    let unit = pagination.texts.per_page_unit.get(ctx);
    let mut select = HtmlSelect::new()
        .aria("label", &label)
        .data("livecell-model", state.per_page_target())
        .data("livecell-events", "change")
        .data("livecell-debounce", "0");
    if state.is_disabled() {
        select = select.disabled();
    }
    for option in options {
        let value = option.to_string();
        let mut element = HtmlOption::new().value(&value);
        if *option == state.per_page() {
            element = element.selected();
        }
        select = select.child(element.child(Html::text(&format!("{value} {unit}"))));
    }
    Some(markup::size_select(select, pagination.size.get(ctx)))
}
