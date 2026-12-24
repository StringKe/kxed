//! 顶栏导航下拉面板内的条目行、链接属性与图标标签徽章内容渲染。

use crate::sdui::panel::declare_skeleton;
use crate::sdui::panel::navigation::badge::NavigationBadge;
use crate::sdui::panel::navigation::render::{marking, Marking};
use crate::sdui::panel::navigation::resolved::ResolvedItem;
use crate::sdui::schema::{Closure, ClosureCtx, ElementKind};
use crate::sdui::{view, AttrBag, AttrBagExt, Lazy, PreEscaped, RenderSink, RenderSsr};

pub(super) fn render_panel_rows(
    items: &[ResolvedItem],
    ctx: &ClosureCtx<'_>,
    sink: &mut RenderSink<'_>,
) {
    let children_class = ElementKind::TOPNAV_CHILDREN.default_classes();
    for item in items.iter().filter(|item| item.is_visible(ctx)) {
        let has_children = item.children().iter().any(|child| child.is_visible(ctx));
        view! {
            <li>
                {Lazy::new(|s| render_item_link(item, ctx, s))}
                @if has_children {
                    <ul class={children_class}>
                        {Lazy::new(|s| render_panel_rows(item.children(), ctx, s))}
                    </ul>
                }
            </li>
        }
        .render_to(sink);
    }
}

/// 面板里重复一遍带子项的条目自己：触发器只负责展开，条目自己的页面仍要有入口。
pub(super) fn render_item_link_flat(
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

pub(super) fn render_item_link(
    item: &ResolvedItem,
    ctx: &ClosureCtx<'_>,
    sink: &mut RenderSink<'_>,
) {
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
    let label_ref = label.as_str();
    if item.url_path().is_empty() || !crate::sdui::url::is_safe_href(item.url_path()) {
        let mut attrs = AttrBag::new().class(ElementKind::TOPNAV_LINK.default_classes());
        if mark == Marking::Trail {
            attrs = attrs.data("kxed-trail", "true");
        }
        view! {
            <span ..&attrs>
                {Lazy::new(|s| render_content(label_ref, icon, badge, ctx, s))}
            </span>
        }
        .render_to(sink);
        return;
    }
    let mut attrs = AttrBag::new()
        .class(ElementKind::TOPNAV_LINK.default_classes())
        .attr("href", item.url_path());
    match mark {
        Marking::Current => {
            attrs = attrs.aria("current", "page").data("kxed-active", "true");
        }
        Marking::Trail => {
            attrs = attrs.data("kxed-trail", "true");
        }
        Marking::Plain => {}
    }
    attrs = target_flags(attrs, item);
    view! {
        <a ..&attrs>
            {Lazy::new(|s| render_content(label_ref, icon, badge, ctx, s))}
        </a>
    }
    .render_to(sink);
}

pub(super) fn target_flags(mut attrs: AttrBag, item: &ResolvedItem) -> AttrBag {
    if item.new_tab {
        attrs = attrs
            .attr("target", "_blank")
            .attr("rel", "noopener noreferrer");
    }
    if !item.external {
        attrs = attrs.data("livecell-navigate", "");
    }
    declare_skeleton(attrs, item.skeleton.as_ref())
}

pub(super) fn render_content(
    label: &str,
    icon: Option<&Closure<PreEscaped<String>>>,
    badge: Option<&NavigationBadge>,
    ctx: &ClosureCtx<'_>,
    sink: &mut RenderSink<'_>,
) {
    let icon_val = icon.map(|i| i.get(ctx));
    let icon_ref = icon_val.as_ref();
    let icon_class = ElementKind::TOPNAV_ICON.default_classes();
    let label_class = ElementKind::TOPNAV_LABEL.default_classes();
    view! {
        @if let Some(icon) = icon_ref {
            <span class={icon_class} aria-hidden="true">{icon}</span>
        }
        <span class={label_class}>{label}</span>
    }
    .render_to(sink);
    if let Some(badge) = badge {
        badge.render_inline(ctx, sink);
    }
}
