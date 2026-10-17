//! 侧栏导航的渲染。这里只读已解析的树：授权在 `Navigation::resolve` 里做完了，
//! 渲染路径上不再有任何裁决，也不再有 await。

use super::resolved::{ResolvedGroup, ResolvedItem, ResolvedNavigation};
use crate::overlay::DROPDOWN_TRANSITION;
use crate::schema::{ClosureCtx, ElementKind, SchemaComponent};
use crate::{Html, HtmlA, HtmlButton, HtmlDiv, HtmlLi, HtmlNav, HtmlSpan, HtmlUl, ToHtml};

/// 导航区默认可访问名的目录 key。页面有多个导航区时用 `PanelLayout::navigation_label` 区分。
pub const DEFAULT_NAVIGATION_LABEL: &str = "sdui-navigation";

impl SchemaComponent for ResolvedNavigation {
    fn render_schema(&self, context: &ClosureCtx<'_>) -> Html {
        render_navigation(self, context, &context.sdui(DEFAULT_NAVIGATION_LABEL))
    }
}

pub(crate) fn render_navigation(
    navigation: &ResolvedNavigation,
    ctx: &ClosureCtx<'_>,
    label: &str,
) -> Html {
    let groups = Html::fragment(
        navigation
            .groups()
            .iter()
            .filter(|group| group.visible.get(ctx))
            .map(|group| render_group(group, ctx)),
    );
    HtmlNav::new()
        .class(ElementKind::NAVIGATION.default_classes())
        .aria("label", label)
        .child(groups)
        .to_html()
        .style(crate::display::display_style())
        .style(crate::style!(file: "assets/panel-navigation.css"))
}

fn render_group(group: &ResolvedGroup, ctx: &ClosureCtx<'_>) -> Html {
    let expanded = group.is_expanded();
    let show = group.is_collapsible().then_some("open");
    let items = render_items(&group.items, ctx, ElementKind::NAV_GROUP_ITEMS, show);
    let mut block = HtmlDiv::new()
        .class(ElementKind::NAV_GROUP.default_classes())
        .data("kxed-group", group.group_key());
    if group.is_collapsible() {
        block = block.attr("x-data", format!("{{open:{expanded}}}"));
    }
    if let Some(header) = group_header(group, ctx, expanded) {
        block = block.child(header);
    }
    block.child(items).to_html()
}

/// 无标题分组不出分组头，条目直接平铺。
fn group_header(group: &ResolvedGroup, ctx: &ClosureCtx<'_>, expanded: bool) -> Option<Html> {
    let label = group.label_text(ctx)?;
    let icon = group.icon.as_ref().map(|icon| {
        HtmlSpan::new()
            .class(ElementKind::NAV_GROUP_ICON.default_classes())
            .aria("hidden", "true")
            .child(icon.get(ctx))
            .to_html()
    });
    let text = HtmlSpan::new()
        .class(ElementKind::NAV_GROUP_LABEL.default_classes())
        .child(Html::text(&label))
        .to_html();
    let content = Html::fragment(icon.into_iter().chain(std::iter::once(text)));
    if !group.is_collapsible() {
        return Some(
            HtmlDiv::new()
                .class(ElementKind::NAV_GROUP_HEADER.default_classes())
                .child(content)
                .to_html(),
        );
    }
    Some(
        HtmlButton::new()
            .class(ElementKind::NAV_GROUP_HEADER.default_classes())
            .r#type("button")
            .aria("expanded", expanded.to_string())
            .attr("x-bind:aria-expanded", "open")
            .attr("x-on:click", "open=!open")
            .child(content)
            .to_html(),
    )
}

fn render_items(
    items: &[ResolvedItem],
    ctx: &ClosureCtx<'_>,
    kind: ElementKind,
    show: Option<&str>,
) -> Html {
    let mut list = HtmlUl::new().class(kind.default_classes());
    if let Some(expression) = show {
        list = list.attr("x-show", expression);
        for (name, value) in DROPDOWN_TRANSITION {
            list = list.attr(name, value);
        }
    }
    list.children(
        items
            .iter()
            .filter(|item| item.is_visible(ctx))
            .map(|item| render_item(item, ctx)),
    )
    .to_html()
}

fn render_item(item: &ResolvedItem, ctx: &ClosureCtx<'_>) -> Html {
    let mut entry = HtmlLi::new().child(item_control(item, ctx));
    if item.children().iter().any(|child| child.is_visible(ctx)) {
        entry = entry.child(render_items(
            item.children(),
            ctx,
            ElementKind::NAV_CHILDREN,
            None,
        ));
    }
    entry.to_html()
}

/// 自己或某个可见后代处于激活态。被 `visible` 藏起来的后代不算，否则父条目会把当前页标记让给一个看不见的子项。
fn shows_active(item: &ResolvedItem, ctx: &ClosureCtx<'_>) -> bool {
    item.is_visible(ctx)
        && (item.is_active() || item.children().iter().any(|child| shows_active(child, ctx)))
}

/// 前缀匹配会让父子条目同时激活。当前页只标最深的那一个，祖先改标所在分支，
/// 侧栏里因此只有一个高亮块。
fn marking(item: &ResolvedItem, ctx: &ClosureCtx<'_>) -> Marking {
    let below = item.children().iter().any(|child| shows_active(child, ctx));
    match (item.is_active(), below) {
        (true, false) => Marking::Current,
        (_, true) => Marking::Trail,
        (false, false) => Marking::Plain,
    }
}

#[derive(Clone, Copy, PartialEq, Eq)]
enum Marking {
    Current,
    Trail,
    Plain,
}

/// 有目标的条目是链接，纯容器条目退回文本块：一个指向 `#` 的假链接会进 tab 序，
/// 按回车却什么都不发生。
fn item_control(item: &ResolvedItem, ctx: &ClosureCtx<'_>) -> Html {
    let content = item_content(item, ctx);
    let mark = marking(item, ctx);
    if item.url_path().is_empty() || !crate::url::is_safe_href(item.url_path()) {
        let mut text = HtmlSpan::new().class(ElementKind::NAV_ITEM.default_classes());
        if mark == Marking::Trail {
            text = text.data("kxed-trail", "true");
        }
        return text.child(content).to_html();
    }
    let mut link = HtmlA::new()
        .class(ElementKind::NAV_ITEM.default_classes())
        .href(item.url_path())
        .child(content);
    match mark {
        Marking::Current => link = link.aria("current", "page").data("kxed-active", "true"),
        Marking::Trail => link = link.data("kxed-trail", "true"),
        Marking::Plain => {}
    }
    if item.new_tab {
        link = link.target("_blank").rel("noopener noreferrer");
    }
    if !item.external {
        link = link.data("livecell-navigate", "");
    }
    link.to_html()
}

fn item_content(item: &ResolvedItem, ctx: &ClosureCtx<'_>) -> Html {
    let icon = item.icon.as_ref().map(|icon| {
        HtmlSpan::new()
            .class(ElementKind::NAV_ITEM_ICON.default_classes())
            .aria("hidden", "true")
            .child(icon.get(ctx))
            .to_html()
    });
    let label = HtmlSpan::new()
        .class(ElementKind::NAV_ITEM_LABEL.default_classes())
        .child(Html::text(&item.label_text(ctx)))
        .to_html();
    let badge = item
        .badge
        .as_ref()
        .and_then(|badge| badge.render(ctx, item.item_key()));
    Html::fragment(icon.into_iter().chain(std::iter::once(label)).chain(badge))
}
