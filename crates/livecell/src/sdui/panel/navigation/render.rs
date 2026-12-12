//! 侧栏导航的渲染。这里只读已解析的树：授权在 `Navigation::resolve` 里完成，渲染路径上没有任何裁决或 await。

use super::badge::{badge_name, navigation_badge_name_target, NavigationBadge};
use super::initials::Initials;
use super::resolved::{ResolvedGroup, ResolvedItem, ResolvedNavigation};
use crate::sdui::panel::declare_skeleton;
use crate::sdui::schema::{ClosureCtx, ElementKind, SchemaComponent};
use crate::sdui::{
    push_style, render_to_string, render_with_assets, AttrBag, AttrBagExt, OverlayPlacement,
    PreEscaped, RenderSink, RenderSsr, Tooltip,
};

/// 导航区默认可访问名的目录 key。页面有多个导航区时用 `PanelLayout::navigation_label` 区分。
pub const DEFAULT_NAVIGATION_LABEL: &str = "sdui-navigation";

impl SchemaComponent for ResolvedNavigation {
    fn render_schema(&self, ctx: &ClosureCtx<'_>, sink: &mut RenderSink<'_>) {
        render_navigation(self, ctx, &ctx.sdui(DEFAULT_NAVIGATION_LABEL), sink);
    }
}

impl RenderSsr for ResolvedNavigation {
    fn render_to(&self, sink: &mut RenderSink<'_>) {
        self.render_schema(&ClosureCtx::empty(), sink);
    }
}

pub(crate) fn render_navigation(
    navigation: &ResolvedNavigation,
    ctx: &ClosureCtx<'_>,
    label: &str,
    sink: &mut RenderSink<'_>,
) {
    let initials = Initials::collect(navigation, ctx);
    sink.buf.push_static("<nav class=\"");
    sink.buf
        .push_attr_escaped(ElementKind::NAVIGATION.default_classes());
    sink.buf.push_static("\" aria-label=\"");
    sink.buf.push_attr_escaped(label);
    sink.buf.push_static("\">");
    for group in navigation.groups() {
        render_group(group, ctx, &initials, sink);
    }
    sink.buf.push_static("</nav>");
    push_style(sink, crate::sdui::display::display_style());
    push_style(
        sink,
        crate::sdui::style!(file: "assets/panel-navigation.css"),
    );
    push_style(
        sink,
        crate::sdui::style!(file: "assets/panel-navigation-groups.css"),
    );
}

fn has_visible_content(group: &ResolvedGroup, ctx: &ClosureCtx<'_>) -> bool {
    if !group.visible.get(ctx) {
        return false;
    }
    group.items.iter().any(|item| item.is_visible(ctx))
        || group.groups.iter().any(|sub| has_visible_content(sub, ctx))
}

fn render_group(
    group: &ResolvedGroup,
    ctx: &ClosureCtx<'_>,
    initials: &Initials,
    sink: &mut RenderSink<'_>,
) {
    if !has_visible_content(group, ctx) {
        return;
    }
    let has_items = group.items.iter().any(|item| item.is_visible(ctx));
    let expanded = group.is_expanded();
    // 状态名不叫 open：分组头外层的 Tooltip 自带 open，同名会让点击切换说明而不是分组。
    let mut block_attrs = AttrBag::new()
        .class(ElementKind::NAV_GROUP.default_classes())
        .data("kxed-group", group.group_key());
    if group.is_collapsible() {
        block_attrs = block_attrs
            .attr("x-data", "kxedNavGroup()")
            .data("kxed-group-open", expanded.to_string())
            .attr("x-bind:data-kxed-group-open", "openState");
    }
    sink.buf.push_static("<div");
    block_attrs.write_to(sink.buf);
    sink.buf.push_static(">");
    render_group_header(group, ctx, expanded, sink);
    if group.is_collapsible() {
        let mut body_attrs = AttrBag::new().class(ElementKind::NAV_GROUP_BODY.default_classes());
        if !expanded {
            body_attrs = body_attrs.bool_attr("inert", true);
        }
        body_attrs = body_attrs.attr("x-bind:inert", "collapsed");
        sink.buf.push_static("<div");
        body_attrs.write_to(sink.buf);
        sink.buf.push_static("><div class=\"");
        sink.buf
            .push_attr_escaped(ElementKind::NAV_GROUP_INNER.default_classes());
        sink.buf.push_static("\">");
        if has_items {
            render_items(&group.items, ctx, initials, ElementKind::NAV_GROUP_ITEMS, sink);
        }
        for sub in &group.groups {
            render_group(sub, ctx, initials, sink);
        }
        sink.buf.push_static("</div></div>");
    } else {
        if has_items {
            render_items(&group.items, ctx, initials, ElementKind::NAV_GROUP_ITEMS, sink);
        }
        for sub in &group.groups {
            render_group(sub, ctx, initials, sink);
        }
    }
    sink.buf.push_static("</div>");
}

/// 无标题分组不出分组头，条目直接平铺。分组头只有文字：分组图标只给顶栏一级入口用，侧栏里与组内条目的图标放在同一列会成对重复。
fn render_group_header(
    group: &ResolvedGroup,
    ctx: &ClosureCtx<'_>,
    expanded: bool,
    sink: &mut RenderSink<'_>,
) {
    let Some(label) = group.label_text(ctx) else {
        return;
    };
    let header_html = render_to_string(|s| {
        if group.is_collapsible() {
            let attrs = AttrBag::new()
                .class(ElementKind::NAV_GROUP_HEADER.default_classes())
                .attr("type", "button")
                .aria("expanded", expanded.to_string())
                .attr("x-bind:aria-expanded", "expanded")
                .attr("x-on:click", "toggle()");
            s.buf.push_static("<button");
            attrs.write_to(s.buf);
            s.buf.push_static("><span class=\"");
            s.buf
                .push_attr_escaped(ElementKind::NAV_GROUP_LABEL.default_classes());
            s.buf.push_static("\">");
            s.buf.push_escaped(&label);
            s.buf.push_static("</span></button>");
        } else {
            s.buf.push_static("<div class=\"");
            s.buf
                .push_attr_escaped(ElementKind::NAV_GROUP_HEADER.default_classes());
            s.buf.push_static("\"><span class=\"");
            s.buf
                .push_attr_escaped(ElementKind::NAV_GROUP_LABEL.default_classes());
            s.buf.push_static("\">");
            s.buf.push_escaped(&label);
            s.buf.push_static("</span></div>");
        }
    });
    // 没有显式 key 的分组按标题文字区分说明，Tooltip 缺省就这样导出 id。
    let key = Some(group.group_key())
        .filter(|key| !key.is_empty())
        .map(|key| format!("nav-group-{key}"));
    collapsed_tooltip(label, key, header_html).render_schema(ctx, sink);
}

/// 桌面折叠态只剩图标列，名称靠 Tooltip 给出；展开态与窄屏由 panel-navigation.css 藏起说明，不与可见文字重复。
fn collapsed_tooltip(label: String, key: Option<String>, target_html: String) -> Tooltip {
    let mut tooltip = Tooltip::raw_html(label, target_html)
        .placement(OverlayPlacement::End)
        .class(ElementKind::NAV_TOOLTIP.default_classes());
    if let Some(key) = key {
        tooltip = tooltip.key(key);
    }
    tooltip
}

/// 图标优先；没有图标时给 `Initials` 算出的首字徽记，折叠后每一项仍看得出是哪一项。徽记只在折叠态显示，读屏读的是标签。
fn render_leading_mark(
    icon: Option<PreEscaped<String>>,
    kind: ElementKind,
    initial: Option<String>,
    sink: &mut RenderSink<'_>,
) {
    match icon {
        Some(icon) => {
            sink.buf.push_static("<span class=\"");
            sink.buf.push_attr_escaped(kind.default_classes());
            sink.buf.push_static("\" aria-hidden=\"true\">");
            icon.render_to(sink);
            sink.buf.push_static("</span>");
        }
        None => {
            if let Some(initial) = initial {
                sink.buf.push_static("<span class=\"");
                sink.buf
                    .push_attr_escaped(ElementKind::NAV_INITIAL.default_classes());
                sink.buf.push_static("\" aria-hidden=\"true\">");
                sink.buf.push_escaped(&initial);
                sink.buf.push_static("</span>");
            }
        }
    }
}

fn render_items(
    items: &[ResolvedItem],
    ctx: &ClosureCtx<'_>,
    initials: &Initials,
    kind: ElementKind,
    sink: &mut RenderSink<'_>,
) {
    sink.buf.push_static("<ul class=\"");
    sink.buf.push_attr_escaped(kind.default_classes());
    sink.buf.push_static("\">");
    for item in items.iter().filter(|item| item.is_visible(ctx)) {
        render_item(item, ctx, initials, sink);
    }
    sink.buf.push_static("</ul>");
}

fn render_item(
    item: &ResolvedItem,
    ctx: &ClosureCtx<'_>,
    initials: &Initials,
    sink: &mut RenderSink<'_>,
) {
    let (control_html, control_assets) =
        render_with_assets(|s| render_item_control(item, ctx, initials, s));
    sink.assets.extend_assets(&control_assets);
    let mut control = collapsed_tooltip(
        collapsed_name(item, ctx),
        Some(format!("nav-{}", item.item_key())),
        control_html,
    );
    if item
        .badge
        .as_ref()
        .is_some_and(NavigationBadge::is_deferred)
    {
        control = control.text_target(navigation_badge_name_target(item.item_key()));
    }
    sink.buf.push_static("<li>");
    control.render_schema(ctx, sink);
    if item.children().iter().any(|child| child.is_visible(ctx)) {
        render_items(
            item.children(),
            ctx,
            initials,
            ElementKind::NAV_CHILDREN,
            sink,
        );
    }
    sink.buf.push_static("</li>");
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
fn render_item_control(
    item: &ResolvedItem,
    ctx: &ClosureCtx<'_>,
    initials: &Initials,
    sink: &mut RenderSink<'_>,
) {
    let mark = marking(item, ctx);
    if item.url_path().is_empty() || !crate::sdui::url::is_safe_href(item.url_path()) {
        let mut attrs = AttrBag::new().class(ElementKind::NAV_ITEM.default_classes());
        if mark == Marking::Trail {
            attrs = attrs.data("kxed-trail", "true");
        }
        sink.buf.push_static("<span");
        attrs.write_to(sink.buf);
        sink.buf.push_static(">");
        render_item_content(item, ctx, initials, sink);
        sink.buf.push_static("</span>");
        return;
    }
    let mut attrs = AttrBag::new().class(ElementKind::NAV_ITEM.default_classes());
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
    if !item.external {
        attrs = attrs.data("livecell-navigate", "");
    }
    attrs = attrs.attr("href", item.url_path());
    if item.new_tab {
        attrs = attrs
            .attr("target", "_blank")
            .attr("rel", "noopener noreferrer");
    }
    attrs = declare_skeleton(attrs, item.skeleton);
    sink.buf.push_static("<a");
    attrs.write_to(sink.buf);
    sink.buf.push_static(">");
    render_item_content(item, ctx, initials, sink);
    sink.buf.push_static("</a>");
}

fn render_item_content(
    item: &ResolvedItem,
    ctx: &ClosureCtx<'_>,
    initials: &Initials,
    sink: &mut RenderSink<'_>,
) {
    let text = item.label_text(ctx);
    render_leading_mark(
        item.icon.as_ref().map(|icon| icon.get(ctx)),
        ElementKind::NAV_ITEM_ICON,
        initials.of(&text),
        sink,
    );
    sink.buf.push_static("<span class=\"");
    sink.buf
        .push_attr_escaped(ElementKind::NAV_ITEM_LABEL.default_classes());
    sink.buf.push_static("\">");
    sink.buf.push_escaped(&text);
    sink.buf.push_static("</span>");
    if let Some(badge) = &item.badge {
        badge.render(ctx, item.item_key(), sink);
    }
}
