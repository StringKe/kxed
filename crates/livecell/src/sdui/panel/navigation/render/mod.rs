//! 侧栏导航的渲染。这里只读已解析的树：授权在 `Navigation::resolve` 里完成，渲染路径上没有任何裁决或 await。

mod item;

use super::initials::Initials;
use super::resolved::{ResolvedGroup, ResolvedItem, ResolvedNavigation};
use crate::sdui::schema::{ClosureCtx, ElementKind, SchemaComponent};
use crate::sdui::{
    AttrBag, AttrBagExt, Lazy, OverlayPlacement, RenderSink, RenderSsr, Tooltip, push_style,
    render_to_string, view,
};
use item::render_items;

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
    let initials_ref = &initials;
    let nav_class = ElementKind::NAVIGATION.default_classes();
    view! {
        <nav class={nav_class} aria-label={label}>
            {Lazy::new(|s| {
                for group in navigation.groups() {
                    render_group(group, ctx, initials_ref, s);
                }
            })}
        </nav>
    }
    .render_to(sink);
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
        crate::sdui::bundles::push_sdui_components(sink);
        block_attrs = block_attrs
            .attr("x-data", "kxedNavGroup()")
            .data("kxed-group-open", expanded.to_string())
            .attr("x-bind:data-kxed-group-open", "openState");
    }
    let collapsible = group.is_collapsible();
    let mut body_attrs = AttrBag::new().class(ElementKind::NAV_GROUP_BODY.default_classes());
    if !expanded {
        body_attrs = body_attrs.bool_attr("inert", true);
    }
    body_attrs = body_attrs.attr("x-bind:inert", "collapsed");
    let body_attrs_ref = &body_attrs;
    let inner_class = ElementKind::NAV_GROUP_INNER.default_classes();
    view! {
        <div ..&block_attrs>
            {Lazy::new(|s| render_group_header(group, ctx, expanded, s))}
            @if collapsible {
                <div ..body_attrs_ref>
                    <div class={inner_class}>
                        {Lazy::new(|s| {
                            if has_items {
                                render_items(&group.items, ctx, initials, ElementKind::NAV_GROUP_ITEMS, s);
                            }
                            for sub in &group.groups {
                                render_group(sub, ctx, initials, s);
                            }
                        })}
                    </div>
                </div>
            } else {
                {Lazy::new(|s| {
                    if has_items {
                        render_items(&group.items, ctx, initials, ElementKind::NAV_GROUP_ITEMS, s);
                    }
                    for sub in &group.groups {
                        render_group(sub, ctx, initials, s);
                    }
                })}
            }
        </div>
    }
    .render_to(sink);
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
    let header_class = ElementKind::NAV_GROUP_HEADER.default_classes();
    let label_class = ElementKind::NAV_GROUP_LABEL.default_classes();
    let label_ref = label.as_str();
    let pending = super::pending::group_badge_color(group, ctx);
    let header_html = render_to_string(|s| {
        if group.is_collapsible() {
            let attrs = AttrBag::new()
                .class(header_class)
                .attr("type", "button")
                .aria("expanded", expanded.to_string())
                .attr("x-bind:aria-expanded", "expanded")
                // 图标栏里分组头看不见也点不了，inert 让它退出 Tab 序。
                .attr("x-bind:inert", "rail")
                .attr("x-on:click", "toggle()");
            view! {
                <button ..&attrs>
                    <span class={label_class}>{label_ref}</span>
                    @if let Some(color) = pending {
                        {Lazy::new(move |s| super::pending::render_pending_dot(color, s))}
                    }
                </button>
            }
            .render_to(s);
        } else {
            view! {
                <div class={header_class}>
                    <span class={label_class}>{label_ref}</span>
                </div>
            }
            .render_to(s);
        }
    });
    // 没有显式 key 的分组按标题文字区分说明，Tooltip 缺省就这样导出 id。
    let key = Some(group.group_key())
        .filter(|key| !key.is_empty())
        .map(|key| format!("nav-group-{key}"));
    collapsed_tooltip(label, key, header_html).render_schema(ctx, sink);
}

/// 桌面折叠态只剩图标列，名称靠 Tooltip 给出；展开态与窄屏由 panel-navigation.css 藏起说明，不与可见文字重复。
pub(crate) fn collapsed_tooltip(
    label: String,
    key: Option<String>,
    target_html: String,
) -> Tooltip {
    let mut tooltip = Tooltip::raw_html(label, target_html)
        .placement(OverlayPlacement::End)
        .class(ElementKind::NAV_TOOLTIP.default_classes());
    if let Some(key) = key {
        tooltip = tooltip.key(key);
    }
    tooltip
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
