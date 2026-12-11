//! 顶栏里的横排导航。Top 布局下有子项的一级入口是下拉（`kxedDisclosure` 开合），Mix 布局下每个一级入口是一个链接，子项交给侧栏。
//! 窄屏的抽屉与 Mix 侧栏另有一份竖排导航，这里因此不写 id 型 morph 目标，延迟徽章只出现在那一份里。

use super::render::{marking, Marking};
use super::resolved::{ResolvedItem, ResolvedNavigation};
use super::split::{top_entries, TopEntry};
use crate::hooks::ShellHook;
use crate::sdui::overlay::{state_key, DROPDOWN_TRANSITION};
use crate::sdui::panel::hook_slots::wrap_shell;
use crate::sdui::panel::{declare_skeleton, scroll_edges, NavigationMode};
use crate::sdui::schema::{Closure, ClosureCtx, ElementKind};
use crate::sdui::{Html, HtmlA, HtmlButton, HtmlLi, HtmlNav, HtmlSpan, HtmlUl, ToHtml};

pub(crate) fn render_top_navigation(
    navigation: &ResolvedNavigation,
    ctx: &ClosureCtx<'_>,
    label: &str,
    mode: NavigationMode,
) -> Html {
    let entries = top_entries(navigation, ctx);
    if entries.is_empty() {
        return Html::default();
    }
    let rows = entries.iter().enumerate().map(|(index, entry)| {
        let row = match mode {
            NavigationMode::Mix => section_body(entry, index, ctx),
            NavigationMode::Side | NavigationMode::Top => more_row(entry, ctx),
        };
        HtmlLi::new()
            .data("kxed-overflow", index.to_string())
            .attr("hidden", "")
            .child(row)
            .to_html()
    });
    let more = more_entry(rows.collect::<Vec<_>>(), ctx);
    let list = HtmlUl::new()
        .class(ElementKind::TOPNAV_LIST.default_classes())
        .children(
            entries
                .iter()
                .enumerate()
                .map(|(index, entry)| match mode {
                    NavigationMode::Mix => section_link(entry, index, ctx),
                    NavigationMode::Side | NavigationMode::Top => top_entry(entry, ctx),
                })
                .chain(std::iter::once(more)),
        );
    let [start, end] = scroll_edges::arrows();
    let list = wrap_shell(
        ctx,
        ShellHook::TopNavStart,
        list.to_html(),
        ShellHook::TopNavEnd,
    );
    let nav = HtmlNav::new()
        .class(ElementKind::TOPNAV.default_classes())
        .class(ElementKind::PANEL_SCROLL_EDGES.default_classes())
        .data("kxed-topnav", mode.token())
        .attr("x-data", "kxedTopnav()")
        .aria("label", label)
        .child(start)
        .child(list)
        .child(end)
        .to_html()
        .style(crate::sdui::display::display_style())
        .style(crate::sdui::style!(file: "assets/panel-topnav.css"));
    scroll_edges::style(nav)
}

/// 放不下的入口收进的「更多」下拉。服务端写出每个入口的一份副本，默认全部隐藏；runtime 量过宽度后把放不下的入口从横排里隐藏，并显示它们的副本，下拉本身没有宽度时也随之隐藏。
fn more_entry(rows: Vec<Html>, ctx: &ClosureCtx<'_>) -> Html {
    let panel_id = "kxed-topnav-more";
    let label = ctx.sdui("sdui-panel-nav-more");
    let trigger = HtmlButton::new()
        .class(ElementKind::TOPNAV_TRIGGER.default_classes())
        .r#type("button")
        .aria("expanded", "false")
        .aria("controls", panel_id)
        .attr("x-ref", "trigger")
        .attr("x-bind:aria-expanded", "open ? 'true' : 'false'")
        .attr("x-on:click", "toggle()")
        .child(content(&label, None, None, ctx));
    let mut panel = HtmlUl::new()
        .id(panel_id)
        .class(ElementKind::TOPNAV_PANEL.default_classes())
        .data("placement", "bottom-end")
        .attr("x-ref", "panel")
        .attr("x-show", "open")
        .attr("x-cloak", "")
        .attr("x-on:click", "close()");
    for (name, value) in DROPDOWN_TRANSITION {
        panel = panel.attr(name, value);
    }
    HtmlLi::new()
        .class(ElementKind::TOPNAV_ENTRY.default_classes())
        .class(ElementKind::TOPNAV_MORE.default_classes())
        .attr("hidden", "")
        .attr("x-data", "kxedDisclosure()")
        .attr("x-on:click.outside", "close()")
        .attr("x-on:focusout", "focusOut($event)")
        .attr("x-on:keydown.escape", "escape($event)")
        .child(trigger)
        .child(panel.children(rows))
        .to_html()
}

/// 「更多」下拉里的一行：没有子项的入口是链接，分组与带子项的入口是小标题加缩进的子项。
fn more_row(entry: &TopEntry<'_>, ctx: &ClosureCtx<'_>) -> Html {
    let heading = |text: String| {
        HtmlSpan::new()
            .class(ElementKind::TOPNAV_HEADING.default_classes())
            .child(Html::text(&text))
            .to_html()
    };
    let (head, children) = match entry {
        TopEntry::Group(group) => (
            heading(group.label_text(ctx).unwrap_or_default()),
            entry.children(),
        ),
        TopEntry::Item(item) => {
            if !item.children().iter().any(|child| child.is_visible(ctx)) {
                return item_link(item, ctx);
            }
            let head = if item.url_path().is_empty() {
                heading(item.label_text(ctx))
            } else {
                item_link_flat(item, ctx)
            };
            (head, entry.children())
        }
    };
    let nested = HtmlUl::new()
        .class(ElementKind::TOPNAV_CHILDREN.default_classes())
        .children(panel_rows(children, ctx).collect::<Vec<_>>())
        .to_html();
    Html::fragment([head, nested])
}

/// Mix 的一级入口只负责切换所在业务域：链到该域第一个可见页面，域内有当前页时高亮。
/// `data-kxed-section` 是它在顶栏里的序号，runtime 据此在点击时先把侧栏换成同序号的那一段，骨架取落地页的形状。
fn section_link(entry: &TopEntry<'_>, index: usize, ctx: &ClosureCtx<'_>) -> Html {
    HtmlLi::new()
        .class(ElementKind::TOPNAV_ENTRY.default_classes())
        .child(section_body(entry, index, ctx))
        .to_html()
}

fn section_body(entry: &TopEntry<'_>, index: usize, ctx: &ClosureCtx<'_>) -> Html {
    let (label, icon, badge) = match entry {
        TopEntry::Group(group) => (
            group.label_text(ctx).unwrap_or_default(),
            group.icon.as_ref(),
            None,
        ),
        TopEntry::Item(item) => (
            item.label_text(ctx),
            item.icon.as_ref(),
            inline_badge(item, ctx),
        ),
    };
    let content = content(&label, icon, badge, ctx);
    let active = entry.contains_active(ctx);
    match entry.landing(ctx) {
        Some(url) => {
            let mut link = HtmlA::new()
                .class(ElementKind::TOPNAV_LINK.default_classes())
                .href(url)
                .data("kxed-section", index.to_string())
                .child(content);
            link = match entry {
                TopEntry::Item(item) if !item.url_path().is_empty() => target_flags(link, item),
                _ => declare_skeleton(
                    link.data("livecell-navigate", ""),
                    entry.landing_item(ctx).and_then(|item| item.skeleton),
                ),
            };
            if active {
                let current =
                    matches!(entry, TopEntry::Item(item) if marking(item, ctx) == Marking::Current);
                link = link
                    .aria("current", if current { "page" } else { "true" })
                    .data("kxed-active", "true");
            }
            link.to_html()
        }
        None => HtmlSpan::new()
            .class(ElementKind::TOPNAV_LINK.default_classes())
            .child(content)
            .to_html(),
    }
}

/// Top 的一级入口：没有可见子项的条目是链接，分组与带子项的条目是下拉，面板里点链接后收起。
fn top_entry(entry: &TopEntry<'_>, ctx: &ClosureCtx<'_>) -> Html {
    let (label, icon, own) = match entry {
        TopEntry::Group(group) => (
            group.label_text(ctx).unwrap_or_default(),
            group.icon.as_ref(),
            None,
        ),
        TopEntry::Item(item) => {
            if !item.children().iter().any(|child| child.is_visible(ctx)) {
                return HtmlLi::new()
                    .class(ElementKind::TOPNAV_ENTRY.default_classes())
                    .child(item_link(item, ctx))
                    .to_html();
            }
            (item.label_text(ctx), item.icon.as_ref(), Some(*item))
        }
    };
    let panel_id = format!("kxed-topnav-{}", state_key(entry.key(), "entry"));
    let mut trigger = HtmlButton::new()
        .class(ElementKind::TOPNAV_TRIGGER.default_classes())
        .r#type("button")
        .aria("expanded", "false")
        .aria("controls", &panel_id)
        .attr("x-ref", "trigger")
        .attr("x-bind:aria-expanded", "open ? 'true' : 'false'")
        .attr("x-on:click", "toggle()")
        .child(content(&label, icon, None, ctx));
    if entry.contains_active(ctx) {
        trigger = trigger.data("kxed-trail", "true");
    }
    let mut panel = HtmlUl::new()
        .id(&panel_id)
        .class(ElementKind::TOPNAV_PANEL.default_classes())
        .attr("x-ref", "panel")
        .attr("x-show", "open")
        .attr("x-cloak", "")
        .attr("x-on:click", "close()");
    for (name, value) in DROPDOWN_TRANSITION {
        panel = panel.attr(name, value);
    }
    let own = own
        .filter(|item| !item.url_path().is_empty())
        .map(|item| HtmlLi::new().child(item_link_flat(item, ctx)).to_html());
    let rows = own.into_iter().chain(panel_rows(entry.children(), ctx));
    HtmlLi::new()
        .class(ElementKind::TOPNAV_ENTRY.default_classes())
        .attr("x-data", "kxedDisclosure()")
        .attr("x-on:click.outside", "close()")
        .attr("x-on:focusout", "focusOut($event)")
        .attr("x-on:keydown.escape", "escape($event)")
        .child(trigger)
        .child(panel.children(rows))
        .to_html()
}

fn panel_rows<'a>(
    items: &'a [ResolvedItem],
    ctx: &'a ClosureCtx<'_>,
) -> impl Iterator<Item = Html> + 'a {
    items
        .iter()
        .filter(|item| item.is_visible(ctx))
        .map(|item| {
            let mut row = HtmlLi::new().child(item_link(item, ctx));
            if item.children().iter().any(|child| child.is_visible(ctx)) {
                row = row.child(
                    HtmlUl::new()
                        .class(ElementKind::TOPNAV_CHILDREN.default_classes())
                        .children(panel_rows(item.children(), ctx).collect::<Vec<_>>())
                        .to_html(),
                );
            }
            row.to_html()
        })
}

/// 面板里重复一遍带子项的条目自己：触发器只负责展开，条目自己的页面仍要有入口。
fn item_link_flat(item: &ResolvedItem, ctx: &ClosureCtx<'_>) -> Html {
    let mark = match marking(item, ctx) {
        Marking::Current => Marking::Current,
        Marking::Trail | Marking::Plain => Marking::Plain,
    };
    link_html(item, ctx, mark)
}

fn item_link(item: &ResolvedItem, ctx: &ClosureCtx<'_>) -> Html {
    link_html(item, ctx, marking(item, ctx))
}

fn link_html(item: &ResolvedItem, ctx: &ClosureCtx<'_>, mark: Marking) -> Html {
    let content = content(
        &item.label_text(ctx),
        item.icon.as_ref(),
        inline_badge(item, ctx),
        ctx,
    );
    if item.url_path().is_empty() || !crate::sdui::url::is_safe_href(item.url_path()) {
        let mut text = HtmlSpan::new().class(ElementKind::TOPNAV_LINK.default_classes());
        if mark == Marking::Trail {
            text = text.data("kxed-trail", "true");
        }
        return text.child(content).to_html();
    }
    let mut link = HtmlA::new()
        .class(ElementKind::TOPNAV_LINK.default_classes())
        .href(item.url_path())
        .child(content);
    match mark {
        Marking::Current => link = link.aria("current", "page").data("kxed-active", "true"),
        Marking::Trail => link = link.data("kxed-trail", "true"),
        Marking::Plain => {}
    }
    target_flags(link, item).to_html()
}

fn target_flags(mut link: HtmlA, item: &ResolvedItem) -> HtmlA {
    if item.new_tab {
        link = link.target("_blank").rel("noopener noreferrer");
    }
    if !item.external {
        link = link.data("livecell-navigate", "");
    }
    declare_skeleton(link, item.skeleton)
}

fn inline_badge(item: &ResolvedItem, ctx: &ClosureCtx<'_>) -> Option<Html> {
    item.badge
        .as_ref()
        .and_then(|badge| badge.render_inline(ctx))
}

fn content(
    label: &str,
    icon: Option<&Closure<Html>>,
    badge: Option<Html>,
    ctx: &ClosureCtx<'_>,
) -> Html {
    let icon = icon.map(|icon| {
        HtmlSpan::new()
            .class(ElementKind::TOPNAV_ICON.default_classes())
            .aria("hidden", "true")
            .child(icon.get(ctx))
            .to_html()
    });
    let text = HtmlSpan::new()
        .class(ElementKind::TOPNAV_LABEL.default_classes())
        .child(Html::text(label))
        .to_html();
    Html::fragment(icon.into_iter().chain(std::iter::once(text)).chain(badge))
}
