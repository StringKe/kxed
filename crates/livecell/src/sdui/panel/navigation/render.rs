//! 侧栏导航的渲染。这里只读已解析的树：授权在 `Navigation::resolve` 里完成，渲染路径上没有任何裁决或 await。

use super::badge::{badge_name, navigation_badge_name_target, NavigationBadge};
use super::initials::Initials;
use super::resolved::{ResolvedGroup, ResolvedItem, ResolvedNavigation};
use crate::sdui::panel::declare_skeleton;
use crate::sdui::schema::{ClosureCtx, ElementKind, SchemaComponent};
use crate::sdui::{Html, HtmlA, HtmlButton, HtmlDiv, HtmlLi, HtmlNav, HtmlSpan, HtmlUl, ToHtml};
use crate::sdui::{OverlayPlacement, Tooltip};

/// 导航区默认可访问名的目录 key。页面有多个导航区时用 `PanelLayout::navigation_label` 区分。
pub const DEFAULT_NAVIGATION_LABEL: &str = "sdui-navigation";

impl SchemaComponent for ResolvedNavigation {
    fn render_schema(&self, ctx: &ClosureCtx<'_>) -> Html {
        render_navigation(self, ctx, &ctx.sdui(DEFAULT_NAVIGATION_LABEL))
    }
}

pub(crate) fn render_navigation(
    navigation: &ResolvedNavigation,
    ctx: &ClosureCtx<'_>,
    label: &str,
) -> Html {
    let initials = Initials::collect(navigation, ctx);
    let groups = Html::fragment(
        navigation
            .groups()
            .iter()
            .filter_map(|group| render_group(group, ctx, &initials)),
    );
    HtmlNav::new()
        .class(ElementKind::NAVIGATION.default_classes())
        .aria("label", label)
        .child(groups)
        .to_html()
        .style(crate::sdui::display::display_style())
        .style(crate::sdui::style!(file: "assets/panel-navigation.css"))
        .style(crate::sdui::style!(file: "assets/panel-navigation-groups.css"))
}

fn render_group(
    group: &ResolvedGroup,
    ctx: &ClosureCtx<'_>,
    initials: &Initials,
) -> Option<Html> {
    if !group.visible.get(ctx) {
        return None;
    }
    let has_items = group.items.iter().any(|item| item.is_visible(ctx));
    let subgroups: Vec<Html> = group
        .groups
        .iter()
        .filter_map(|sub| render_group(sub, ctx, initials))
        .collect();
    if !has_items && subgroups.is_empty() {
        return None;
    }
    let expanded = group.is_expanded();
    // 状态名不叫 open：分组头外层的 Tooltip 自带 open，同名会让点击切换说明而不是分组。
    let items =
        has_items.then(|| render_items(&group.items, ctx, initials, ElementKind::NAV_GROUP_ITEMS));
    let children = Html::fragment(items.into_iter().chain(subgroups));
    let mut block = HtmlDiv::new()
        .class(ElementKind::NAV_GROUP.default_classes())
        .data("kxed-group", group.group_key());
    let content = if group.is_collapsible() {
        block = block
            .attr("x-data", "kxedNavGroup()")
            .data("kxed-group-open", expanded.to_string())
            .attr("x-bind:data-kxed-group-open", "openState");
        let inner = HtmlDiv::new()
            .class(ElementKind::NAV_GROUP_INNER.default_classes())
            .child(children)
            .to_html();
        let mut body = HtmlDiv::new()
            .class(ElementKind::NAV_GROUP_BODY.default_classes())
            .attr("x-bind:inert", "collapsed")
            .child(inner);
        if !expanded {
            body = body.attr("inert", "");
        }
        body.to_html()
    } else {
        children
    };
    if let Some(header) = group_header(group, ctx, expanded) {
        block = block.child(header);
    }
    Some(block.child(content).to_html())
}

/// 无标题分组不出分组头，条目直接平铺。分组头只有文字：分组图标只给顶栏一级入口用，侧栏里与组内条目的图标放在同一列会成对重复。
fn group_header(group: &ResolvedGroup, ctx: &ClosureCtx<'_>, expanded: bool) -> Option<Html> {
    let label = group.label_text(ctx)?;
    let content = HtmlSpan::new()
        .class(ElementKind::NAV_GROUP_LABEL.default_classes())
        .child(Html::text(&label))
        .to_html();
    let header = if group.is_collapsible() {
        HtmlButton::new()
            .class(ElementKind::NAV_GROUP_HEADER.default_classes())
            .r#type("button")
            .aria("expanded", expanded.to_string())
            .attr("x-bind:aria-expanded", "expanded")
            .attr("x-on:click", "toggle()")
            .child(content)
            .to_html()
    } else {
        HtmlDiv::new()
            .class(ElementKind::NAV_GROUP_HEADER.default_classes())
            .child(content)
            .to_html()
    };
    // 没有显式 key 的分组按标题文字区分说明，Tooltip 缺省就这样导出 id。
    let key = Some(group.group_key())
        .filter(|key| !key.is_empty())
        .map(|key| format!("nav-group-{key}"));
    Some(collapsed_tooltip(label, key, header).render_schema(ctx))
}

/// 桌面折叠态只剩图标列，名称靠 Tooltip 给出；展开态与窄屏由 panel-navigation.css 藏起说明，不与可见文字重复。
fn collapsed_tooltip(label: String, key: Option<String>, target: Html) -> Tooltip {
    let mut tooltip = Tooltip::html(label, target)
        .placement(OverlayPlacement::End)
        .class(ElementKind::NAV_TOOLTIP.default_classes());
    if let Some(key) = key {
        tooltip = tooltip.key(key);
    }
    tooltip
}

/// 图标优先；没有图标时给 `Initials` 算出的首字徽记，折叠后每一项仍看得出是哪一项。徽记只在折叠态显示，读屏读的是标签。
fn leading_mark(icon: Option<Html>, kind: ElementKind, initial: Option<String>) -> Option<Html> {
    match icon {
        Some(icon) => Some(
            HtmlSpan::new()
                .class(kind.default_classes())
                .aria("hidden", "true")
                .child(icon)
                .to_html(),
        ),
        None => initial.map(|initial| {
            HtmlSpan::new()
                .class(ElementKind::NAV_INITIAL.default_classes())
                .aria("hidden", "true")
                .child(Html::text(&initial))
                .to_html()
        }),
    }
}

fn render_items(
    items: &[ResolvedItem],
    ctx: &ClosureCtx<'_>,
    initials: &Initials,
    kind: ElementKind,
) -> Html {
    HtmlUl::new()
        .class(kind.default_classes())
        .children(
            items
                .iter()
                .filter(|item| item.is_visible(ctx))
                .map(|item| render_item(item, ctx, initials)),
        )
        .to_html()
}

fn render_item(item: &ResolvedItem, ctx: &ClosureCtx<'_>, initials: &Initials) -> Html {
    let mut control = collapsed_tooltip(
        collapsed_name(item, ctx),
        Some(format!("nav-{}", item.item_key())),
        item_control(item, ctx, initials),
    );
    if item
        .badge
        .as_ref()
        .is_some_and(NavigationBadge::is_deferred)
    {
        control = control.text_target(navigation_badge_name_target(item.item_key()));
    }
    let control = control.render_schema(ctx);
    let mut entry = HtmlLi::new().child(control);
    if item.children().iter().any(|child| child.is_visible(ctx)) {
        entry = entry.child(render_items(
            item.children(),
            ctx,
            initials,
            ElementKind::NAV_CHILDREN,
        ));
    }
    entry.to_html()
}

/// 折叠后徽章只剩角标圆点，计数写进名称说明；延迟徽章渲染时还没有数字，说明先只有名称，名称包在 `navigation_badge_name_target` 里，推送端补计数时一并替换。
fn collapsed_name(item: &ResolvedItem, ctx: &ClosureCtx<'_>) -> String {
    let count = item.badge.as_ref().and_then(|badge| badge.text(ctx));
    badge_name(&item.label_text(ctx), count.as_deref().unwrap_or(""), ctx)
}

/// 自己或某个可见后代处于激活态。被 `visible` 藏起来的后代不算，否则父条目会把当前页标记让给一个看不见的子项。
pub(super) fn shows_active(item: &ResolvedItem, ctx: &ClosureCtx<'_>) -> bool {
    item.is_visible(ctx)
        && (item.is_active() || item.children().iter().any(|child| shows_active(child, ctx)))
}

/// 前缀匹配会让父子条目同时激活。当前页只标最深的那一个，祖先改标所在分支，侧栏里因此只有一个高亮块。
pub(super) fn marking(item: &ResolvedItem, ctx: &ClosureCtx<'_>) -> Marking {
    let below = item.children().iter().any(|child| shows_active(child, ctx));
    match (item.is_active(), below) {
        (true, false) => Marking::Current,
        (_, true) => Marking::Trail,
        (false, false) => Marking::Plain,
    }
}

#[derive(Clone, Copy, PartialEq, Eq)]
pub(super) enum Marking {
    Current,
    Trail,
    Plain,
}

/// 有目标的条目是链接，纯容器条目退回文本块：一个指向 `#` 的假链接会进 tab 序，按回车却什么都不发生。
fn item_control(item: &ResolvedItem, ctx: &ClosureCtx<'_>, initials: &Initials) -> Html {
    let content = item_content(item, ctx, initials);
    let mark = marking(item, ctx);
    if item.url_path().is_empty() || !crate::sdui::url::is_safe_href(item.url_path()) {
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
    declare_skeleton(link, item.skeleton).to_html()
}

fn item_content(item: &ResolvedItem, ctx: &ClosureCtx<'_>, initials: &Initials) -> Html {
    let text = item.label_text(ctx);
    let mark = leading_mark(
        item.icon.as_ref().map(|icon| icon.get(ctx)),
        ElementKind::NAV_ITEM_ICON,
        initials.of(&text),
    );
    let label = HtmlSpan::new()
        .class(ElementKind::NAV_ITEM_LABEL.default_classes())
        .child(Html::text(&text))
        .to_html();
    let badge = item
        .badge
        .as_ref()
        .and_then(|badge| badge.render(ctx, item.item_key()));
    Html::fragment(mark.into_iter().chain(std::iter::once(label)).chain(badge))
}
