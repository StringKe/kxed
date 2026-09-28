//! 分页的 DOM：`<nav>` 里是总数文案、页码列表与每页条数下拉。事件模式下页码是带结构化调用的按钮，
//! URL 模式下是 `data-livecell-navigate` 链接，浏览器回退、新标签打开与复制地址都落回同一页。

use super::component::Pagination;
use super::range::{page_items, PageItem};
use super::{PAGINATION, PAGINATION_ITEM};
use crate::schema::{ClosureCtx, ElementKind};
use crate::{
    Html, HtmlA, HtmlButton, HtmlLabel, HtmlLi, HtmlNav, HtmlOption, HtmlSelect, HtmlSpan, HtmlUl,
    ToHtml,
};
use serde_json::json;

#[derive(Clone, Copy)]
enum Step {
    First,
    Previous,
    Next,
    Last,
}

impl Step {
    const fn icon(self) -> &'static str {
        match self {
            Self::First => "first",
            Self::Previous => "prev",
            Self::Next => "next",
            Self::Last => "last",
        }
    }
}

pub(super) fn render(pagination: &Pagination, ctx: &ClosureCtx<'_>) -> Html {
    let state = &pagination.state;
    let pages = state.total_pages();
    if pagination.hide_on_single_page && pages <= 1 {
        return Html::default();
    }
    let mut nav = HtmlNav::new()
        .class(PAGINATION.default_classes())
        .data("livecell-key", format!("pagination:{}", state.name()))
        .aria("label", pagination.texts.label.get(ctx));
    if pagination.small {
        nav = nav.class("kxed-pagination-sm");
    }
    if pagination.simple {
        nav = nav.class("kxed-pagination-simple");
    }
    if state.is_disabled() {
        nav = nav.data("disabled", "");
    }
    if pagination.show_total {
        nav = nav.child(total(pagination, ctx, pages));
    }
    nav = nav.child(list(pagination, ctx, pages));
    if let Some(select) = size_changer(pagination, ctx) {
        nav = nav.child(select);
    }
    nav.to_html()
        .style(crate::style!(file: "assets/pagination.css"))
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
        items.push(
            HtmlLi::new()
                .child(
                    HtmlSpan::new()
                        .class("kxed-pagination-simple-pager")
                        .aria("current", "page")
                        .child(Html::text(&format!("{current} / {pages}"))),
                )
                .to_html(),
        );
    } else {
        for item in page_items(current, pages, pagination.siblings, pagination.boundaries) {
            items.push(match item {
                PageItem::Page(page) => page_item(pagination, ctx, page, page == current),
                PageItem::Gap => gap(),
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
    HtmlUl::new()
        .class("kxed-pagination-list")
        .children(items)
        .to_html()
}

fn step(pagination: &Pagination, ctx: &ClosureCtx<'_>, kind: Step, target: Option<u32>) -> Html {
    let texts = &pagination.texts;
    let label = match kind {
        Step::First => texts.first.get(ctx),
        Step::Previous => texts.previous.get(ctx),
        Step::Next => texts.next.get(ctx),
        Step::Last => texts.last.get(ctx),
    };
    let icon = HtmlSpan::new()
        .class("kxed-pagination-icon")
        .data("icon", kind.icon())
        .aria("hidden", "true")
        .to_html();
    let relation = match kind {
        Step::Previous => Some("prev"),
        Step::Next => Some("next"),
        Step::First | Step::Last => None,
    };
    let control = link(pagination, target, relation, &label, icon, false);
    HtmlLi::new().child(control).to_html()
}

fn page_item(pagination: &Pagination, ctx: &ClosureCtx<'_>, page: u32, current: bool) -> Html {
    let label = format!("{} {page}", pagination.texts.page.get(ctx));
    let text = Html::text(&page.to_string());
    let control = link(pagination, Some(page), None, &label, text, current);
    HtmlLi::new().child(control).to_html()
}

/// 当前页不带动作，禁用或无处可去的控件渲染成 disabled 按钮：没有 href 的 `<a>` 不可聚焦，
/// 键盘用户会直接跳过它而不知道原因。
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
            let mut anchor = HtmlA::new()
                .class(PAGINATION_ITEM.default_classes())
                .href(state.page_url(page))
                .aria("label", label)
                .data("livecell-navigate", "")
                .child(content);
            if let Some(relation) = relation {
                anchor = anchor.rel(relation);
            }
            if current {
                anchor = anchor.aria("current", "page");
            }
            return anchor.to_html();
        }
    }
    let mut button = HtmlButton::new()
        .class(PAGINATION_ITEM.default_classes())
        .r#type("button")
        .aria("label", label)
        .child(content);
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

fn gap() -> Html {
    HtmlLi::new()
        .child(
            HtmlSpan::new()
                .class("kxed-pagination-ellipsis")
                .aria("hidden", "true")
                .child(Html::text("...")),
        )
        .to_html()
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
        .class(ElementKind::INPUT.default_classes())
        .class(ElementKind::SELECT.default_classes())
        .class("kxed-pagination-select")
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
    Some(
        HtmlLabel::new()
            .class("kxed-pagination-size")
            .child(select)
            .to_html(),
    )
}
