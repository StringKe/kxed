//! 顶栏里的横排导航。Top 布局下有子项的一级入口是下拉（`kxedDisclosure` 开合），Mix 布局下每个一级入口是一个链接，子项交给侧栏。
//! 窄屏的抽屉与 Mix 侧栏另有一份竖排导航，这里因此不写 id 型 morph 目标，延迟徽章只出现在那一份里。

use super::badge::NavigationBadge;
use super::render::{marking, Marking};
use super::resolved::{ResolvedItem, ResolvedNavigation};
use super::split::{top_entries, TopEntry};
use crate::hooks::ShellHook;
use crate::sdui::overlay::{state_key, DROPDOWN_TRANSITION};
use crate::sdui::panel::hook_slots::wrap_shell;
use crate::sdui::panel::{declare_skeleton, scroll_edges, NavigationMode};
use crate::sdui::schema::{Closure, ClosureCtx, ElementKind};
use crate::sdui::{push_style, AttrBag, AttrBagExt, PreEscaped, RenderSink, RenderSsr};

pub(crate) fn render_top_navigation(
    navigation: &ResolvedNavigation,
    ctx: &ClosureCtx<'_>,
    label: &str,
    mode: NavigationMode,
    sink: &mut RenderSink<'_>,
) {
    let entries = top_entries(navigation, ctx);
    if entries.is_empty() {
        return;
    }
    let nav_attrs = AttrBag::new()
        .class(ElementKind::TOPNAV.default_classes())
        .class(ElementKind::PANEL_SCROLL_EDGES.default_classes())
        .data("kxed-topnav", mode.token())
        .attr("x-data", "kxedTopnav()")
        .aria("label", label);
    sink.buf.push_static("<nav");
    nav_attrs.write_to(sink.buf);
    sink.buf.push_static(">");
    scroll_edges::push_arrow(sink, "start");
    wrap_shell(
        ctx,
        ShellHook::TopNavStart,
        ShellHook::TopNavEnd,
        sink,
        |sink| {
            sink.buf.push_static("<ul class=\"");
            sink.buf
                .push_attr_escaped(ElementKind::TOPNAV_LIST.default_classes());
            sink.buf.push_static("\">");
            for (index, entry) in entries.iter().enumerate() {
                match mode {
                    NavigationMode::Mix => render_section_link(entry, index, ctx, sink),
                    NavigationMode::Side | NavigationMode::Top => render_top_entry(entry, ctx, sink),
                }
            }
            render_more_entry(&entries, mode, ctx, sink);
            sink.buf.push_static("</ul>");
        },
    );
    scroll_edges::push_arrow(sink, "end");
    sink.buf.push_static("</nav>");
    push_style(sink, crate::sdui::display::display_style());
    push_style(
        sink,
        crate::sdui::style!(file: "assets/panel-topnav.css"),
    );
    scroll_edges::push_scroll_edges_style(sink);
}

/// 放不下的入口收进的「更多」下拉。服务端写出每个入口的一份副本，默认全部隐藏；runtime 量过宽度后把放不下的入口从横排里隐藏，并显示它们的副本，下拉本身没有宽度时也随之隐藏。
fn render_more_entry(
    entries: &[TopEntry<'_>],
    mode: NavigationMode,
    ctx: &ClosureCtx<'_>,
    sink: &mut RenderSink<'_>,
) {
    let panel_id = "kxed-topnav-more";
    let label = ctx.sdui("sdui-panel-nav-more");
    let li_attrs = AttrBag::new()
        .class(ElementKind::TOPNAV_ENTRY.default_classes())
        .class(ElementKind::TOPNAV_MORE.default_classes())
        .attr("hidden", "")
        .attr("x-data", "kxedDisclosure()")
        .attr("x-on:click.outside", "close()")
        .attr("x-on:focusout", "focusOut($event)")
        .attr("x-on:keydown.escape", "escape($event)");
    let trigger_attrs = AttrBag::new()
        .class(ElementKind::TOPNAV_TRIGGER.default_classes())
        .attr("type", "button")
        .aria("expanded", "false")
        .aria("controls", panel_id)
        .attr("x-ref", "trigger")
        .attr("x-bind:aria-expanded", "open ? 'true' : 'false'")
        .attr("x-on:click", "toggle()");
    let mut panel_attrs = AttrBag::new()
        .id(panel_id)
        .class(ElementKind::TOPNAV_PANEL.default_classes())
        .data("placement", "bottom-end")
        .attr("x-ref", "panel")
        .attr("x-show", "open")
        .attr("x-cloak", "")
        .attr("x-on:click", "close()");
    for (name, value) in DROPDOWN_TRANSITION {
        panel_attrs = panel_attrs.attr(name, value);
    }

    sink.buf.push_static("<li");
    li_attrs.write_to(sink.buf);
    sink.buf.push_static("><button");
    trigger_attrs.write_to(sink.buf);
    sink.buf.push_static(">");
    render_content(&label, None, None, ctx, sink);
    sink.buf.push_static("</button><ul");
    panel_attrs.write_to(sink.buf);
    sink.buf.push_static(">");
    for (index, entry) in entries.iter().enumerate() {
        sink.buf.push_static("<li data-kxed-overflow=\"");
        sink.buf.push_usize(index);
        sink.buf.push_static("\" hidden=\"\">");
        match mode {
            NavigationMode::Mix => render_section_body(entry, index, ctx, sink),
            NavigationMode::Side | NavigationMode::Top => render_more_row(entry, ctx, sink),
        }
        sink.buf.push_static("</li>");
    }
    sink.buf.push_static("</ul></li>");
}

/// 「更多」下拉里的一行：没有子项的入口是链接，分组与带子项的入口是小标题加缩进的子项。
fn render_more_row(entry: &TopEntry<'_>, ctx: &ClosureCtx<'_>, sink: &mut RenderSink<'_>) {
    let render_heading = |text: &str, sink: &mut RenderSink<'_>| {
        sink.buf.push_static("<span class=\"");
        sink.buf
            .push_attr_escaped(ElementKind::TOPNAV_HEADING.default_classes());
        sink.buf.push_static("\">");
        sink.buf.push_escaped(text);
        sink.buf.push_static("</span>");
    };
    let children = match entry {
        TopEntry::Group(group) => {
            render_heading(&group.label_text(ctx).unwrap_or_default(), sink);
            entry.children()
        }
        TopEntry::Item(item) => {
            if !item.children().iter().any(|child| child.is_visible(ctx)) {
                render_item_link(item, ctx, sink);
                return;
            }
            if item.url_path().is_empty() {
                render_heading(&item.label_text(ctx), sink);
            } else {
                render_item_link_flat(item, ctx, sink);
            }
            entry.children()
        }
    };
    sink.buf.push_static("<ul class=\"");
    sink.buf
        .push_attr_escaped(ElementKind::TOPNAV_CHILDREN.default_classes());
    sink.buf.push_static("\">");
    render_panel_rows(children, ctx, sink);
    sink.buf.push_static("</ul>");
}

/// Mix 的一级入口只负责切换所在业务域：链到该域第一个可见页面，域内有当前页时高亮。
/// `data-kxed-section` 是它在顶栏里的序号，runtime 据此在点击时先把侧栏换成同序号的那一段，骨架取落地页的形状。
fn render_section_link(
    entry: &TopEntry<'_>,
    index: usize,
    ctx: &ClosureCtx<'_>,
    sink: &mut RenderSink<'_>,
) {
    sink.buf.push_static("<li class=\"");
    sink.buf
        .push_attr_escaped(ElementKind::TOPNAV_ENTRY.default_classes());
    sink.buf.push_static("\">");
    render_section_body(entry, index, ctx, sink);
    sink.buf.push_static("</li>");
}

fn render_section_body(
    entry: &TopEntry<'_>,
    index: usize,
    ctx: &ClosureCtx<'_>,
    sink: &mut RenderSink<'_>,
) {
    let (label, icon, badge) = match entry {
        TopEntry::Group(group) => (
            group.label_text(ctx).unwrap_or_default(),
            group.icon.as_ref(),
            None,
        ),
        TopEntry::Item(item) => (
            item.label_text(ctx),
            item.icon.as_ref(),
            item.badge.as_ref(),
        ),
    };
    let active = entry.contains_active(ctx);
    match entry.landing(ctx) {
        Some(url) => {
            let mut attrs = AttrBag::new()
                .class(ElementKind::TOPNAV_LINK.default_classes())
                .attr("href", url)
                .data("kxed-section", index.to_string());
            attrs = match entry {
                TopEntry::Item(item) if !item.url_path().is_empty() => target_flags(attrs, item),
                _ => declare_skeleton(
                    attrs.data("livecell-navigate", ""),
                    entry.landing_item(ctx).and_then(|item| item.skeleton),
                ),
            };
            if active {
                let current =
                    matches!(entry, TopEntry::Item(item) if marking(item, ctx) == Marking::Current);
                attrs = attrs
                    .aria("current", if current { "page" } else { "true" })
                    .data("kxed-active", "true");
            }
            sink.buf.push_static("<a");
            attrs.write_to(sink.buf);
            sink.buf.push_static(">");
            render_content(&label, icon, badge, ctx, sink);
            sink.buf.push_static("</a>");
        }
        None => {
            sink.buf.push_static("<span class=\"");
            sink.buf
                .push_attr_escaped(ElementKind::TOPNAV_LINK.default_classes());
            sink.buf.push_static("\">");
            render_content(&label, icon, badge, ctx, sink);
            sink.buf.push_static("</span>");
        }
    }
}

/// Top 的一级入口：没有可见子项的条目是链接，分组与带子项的条目是下拉，面板里点链接后收起。
fn render_top_entry(entry: &TopEntry<'_>, ctx: &ClosureCtx<'_>, sink: &mut RenderSink<'_>) {
    let (label, icon, own) = match entry {
        TopEntry::Group(group) => (
            group.label_text(ctx).unwrap_or_default(),
            group.icon.as_ref(),
            None,
        ),
        TopEntry::Item(item) => {
            if !item.children().iter().any(|child| child.is_visible(ctx)) {
                sink.buf.push_static("<li class=\"");
                sink.buf
                    .push_attr_escaped(ElementKind::TOPNAV_ENTRY.default_classes());
                sink.buf.push_static("\">");
                render_item_link(item, ctx, sink);
                sink.buf.push_static("</li>");
                return;
            }
            (item.label_text(ctx), item.icon.as_ref(), Some(*item))
        }
    };
    let panel_id = format!("kxed-topnav-{}", state_key(entry.key(), "entry"));
    let li_attrs = AttrBag::new()
        .class(ElementKind::TOPNAV_ENTRY.default_classes())
        .attr("x-data", "kxedDisclosure()")
        .attr("x-on:click.outside", "close()")
        .attr("x-on:focusout", "focusOut($event)")
        .attr("x-on:keydown.escape", "escape($event)");
    let mut trigger_attrs = AttrBag::new()
        .class(ElementKind::TOPNAV_TRIGGER.default_classes())
        .attr("type", "button")
        .aria("expanded", "false")
        .aria("controls", &panel_id)
        .attr("x-ref", "trigger")
        .attr("x-bind:aria-expanded", "open ? 'true' : 'false'")
        .attr("x-on:click", "toggle()");
    if entry.contains_active(ctx) {
        trigger_attrs = trigger_attrs.data("kxed-trail", "true");
    }
    let mut panel_attrs = AttrBag::new()
        .id(&panel_id)
        .class(ElementKind::TOPNAV_PANEL.default_classes())
        .attr("x-ref", "panel")
        .attr("x-show", "open")
        .attr("x-cloak", "")
        .attr("x-on:click", "close()");
    for (name, value) in DROPDOWN_TRANSITION {
        panel_attrs = panel_attrs.attr(name, value);
    }

    sink.buf.push_static("<li");
    li_attrs.write_to(sink.buf);
    sink.buf.push_static("><button");
    trigger_attrs.write_to(sink.buf);
    sink.buf.push_static(">");
    render_content(&label, icon, None, ctx, sink);
    sink.buf.push_static("</button><ul");
    panel_attrs.write_to(sink.buf);
    sink.buf.push_static(">");
    if let Some(item) = own.filter(|item| !item.url_path().is_empty()) {
        sink.buf.push_static("<li>");
        render_item_link_flat(item, ctx, sink);
        sink.buf.push_static("</li>");
    }
    render_panel_rows(entry.children(), ctx, sink);
    sink.buf.push_static("</ul></li>");
}

fn render_panel_rows(
    items: &[ResolvedItem],
    ctx: &ClosureCtx<'_>,
    sink: &mut RenderSink<'_>,
) {
    for item in items.iter().filter(|item| item.is_visible(ctx)) {
        sink.buf.push_static("<li>");
        render_item_link(item, ctx, sink);
        if item.children().iter().any(|child| child.is_visible(ctx)) {
            sink.buf.push_static("<ul class=\"");
            sink.buf
                .push_attr_escaped(ElementKind::TOPNAV_CHILDREN.default_classes());
            sink.buf.push_static("\">");
            render_panel_rows(item.children(), ctx, sink);
            sink.buf.push_static("</ul>");
        }
        sink.buf.push_static("</li>");
    }
}

/// 面板里重复一遍带子项的条目自己：触发器只负责展开，条目自己的页面仍要有入口。
fn render_item_link_flat(
    item: &ResolvedItem,
    ctx: &ClosureCtx<'_>,
    sink: &mut RenderSink<'_>,
) {
    let mark = match marking(item, ctx) {
        Marking::Current => Marking::Current,
        Marking::Trail | Marking::Plain => Marking::Plain,
    };
    render_link_html(item, ctx, mark, sink);
}

fn render_item_link(item: &ResolvedItem, ctx: &ClosureCtx<'_>, sink: &mut RenderSink<'_>) {
    render_link_html(item, ctx, marking(item, ctx), sink);
}

fn render_link_html(
    item: &ResolvedItem,
    ctx: &ClosureCtx<'_>,
    mark: Marking,
    sink: &mut RenderSink<'_>,
) {
    let label = item.label_text(ctx);
    let icon = item.icon.as_ref();
    let badge = item.badge.as_ref();
    if item.url_path().is_empty() || !crate::sdui::url::is_safe_href(item.url_path()) {
        let mut attrs = AttrBag::new().class(ElementKind::TOPNAV_LINK.default_classes());
        if mark == Marking::Trail {
            attrs = attrs.data("kxed-trail", "true");
        }
        sink.buf.push_static("<span");
        attrs.write_to(sink.buf);
        sink.buf.push_static(">");
        render_content(&label, icon, badge, ctx, sink);
        sink.buf.push_static("</span>");
        return;
    }
    let mut attrs = AttrBag::new()
        .class(ElementKind::TOPNAV_LINK.default_classes())
        .attr("href", item.url_path());
    match mark {
        Marking::Current => {
            attrs = attrs
                .aria("current", "page")
                .data("kxed-active", "true");
        }
        Marking::Trail => {
            attrs = attrs.data("kxed-trail", "true");
        }
        Marking::Plain => {}
    }
    attrs = target_flags(attrs, item);
    sink.buf.push_static("<a");
    attrs.write_to(sink.buf);
    sink.buf.push_static(">");
    render_content(&label, icon, badge, ctx, sink);
    sink.buf.push_static("</a>");
}

fn target_flags(mut attrs: AttrBag, item: &ResolvedItem) -> AttrBag {
    if item.new_tab {
        attrs = attrs
            .attr("target", "_blank")
            .attr("rel", "noopener noreferrer");
    }
    if !item.external {
        attrs = attrs.data("livecell-navigate", "");
    }
    declare_skeleton(attrs, item.skeleton)
}

fn render_content(
    label: &str,
    icon: Option<&Closure<PreEscaped<String>>>,
    badge: Option<&NavigationBadge>,
    ctx: &ClosureCtx<'_>,
    sink: &mut RenderSink<'_>,
) {
    if let Some(icon) = icon {
        sink.buf.push_static("<span class=\"");
        sink.buf
            .push_attr_escaped(ElementKind::TOPNAV_ICON.default_classes());
        sink.buf.push_static("\" aria-hidden=\"true\">");
        icon.get(ctx).render_to(sink);
        sink.buf.push_static("</span>");
    }
    sink.buf.push_static("<span class=\"");
    sink.buf
        .push_attr_escaped(ElementKind::TOPNAV_LABEL.default_classes());
    sink.buf.push_static("\">");
    sink.buf.push_escaped(label);
    sink.buf.push_static("</span>");
    if let Some(badge) = badge {
        badge.render_inline(ctx, sink);
    }
}
