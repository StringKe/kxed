//! 侧栏导航条目的渲染：图标或首字徽记、提示框、链接与嵌套子条目。

use super::{collapsed_tooltip, marking, Marking};
use crate::sdui::panel::declare_skeleton;
use crate::sdui::panel::navigation::badge::{
    badge_name, navigation_badge_name_target, NavigationBadge,
};
use crate::sdui::panel::navigation::initials::Initials;
use crate::sdui::panel::navigation::resolved::ResolvedItem;
use crate::sdui::schema::{ClosureCtx, ElementKind, SchemaComponent};
use crate::sdui::{
    render_with_assets, view, AttrBag, AttrBagExt, Lazy, PreEscaped, RenderSink, RenderSsr,
};

/// 图标优先；没有图标时给 `Initials` 算出的首字徽记，折叠后每一项仍看得出是哪一项。徽记只在折叠态显示，读屏读的是标签。
fn render_leading_mark(
    icon: Option<PreEscaped<String>>,
    kind: ElementKind,
    initial: Option<String>,
    sink: &mut RenderSink<'_>,
) {
    match icon {
        Some(icon) => {
            let class = kind.default_classes();
            view! {
                <span class={class} aria-hidden="true">{&icon}</span>
            }
            .render_to(sink);
        }
        None => {
            if let Some(initial) = initial {
                let class = ElementKind::NAV_INITIAL.default_classes();
                view! {
                    <span class={class} aria-hidden="true">{&initial}</span>
                }
                .render_to(sink);
            }
        }
    }
}

pub(super) fn render_items(
    items: &[ResolvedItem],
    ctx: &ClosureCtx<'_>,
    initials: &Initials,
    kind: ElementKind,
    sink: &mut RenderSink<'_>,
) {
    let class = kind.default_classes();
    view! {
        <ul class={class}>
            {Lazy::new(|s| {
                for item in items.iter().filter(|item| item.is_visible(ctx)) {
                    render_item(item, ctx, initials, s);
                }
            })}
        </ul>
    }
    .render_to(sink);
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
    let control_ref = &control;
    let has_children = item.children().iter().any(|child| child.is_visible(ctx));
    view! {
        <li>
            {Lazy::new(|s| {
                control_ref.render_schema(ctx, s);
                if has_children {
                    render_items(
                        item.children(),
                        ctx,
                        initials,
                        ElementKind::NAV_CHILDREN,
                        s,
                    );
                }
            })}
        </li>
    }
    .render_to(sink);
}

/// 折叠后徽章只剩角标圆点，计数写进名称说明；延迟徽章渲染时还没有数字，说明先只有名称，名称包在 `navigation_badge_name_target` 里，推送端补计数时一并替换。
fn collapsed_name(item: &ResolvedItem, ctx: &ClosureCtx<'_>) -> String {
    let count = item.badge.as_ref().and_then(|badge| badge.text(ctx));
    badge_name(&item.label_text(ctx), count.as_deref().unwrap_or(""), ctx)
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
        view! {
            <span ..&attrs>
                {Lazy::new(|s| render_item_content(item, ctx, initials, s))}
            </span>
        }
        .render_to(sink);
        return;
    }
    let mut attrs = AttrBag::new().class(ElementKind::NAV_ITEM.default_classes());
    match mark {
        Marking::Current => {
            attrs = attrs.aria("current", "page").data("kxed-active", "true");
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
    attrs = declare_skeleton(attrs, item.skeleton.as_ref());
    view! {
        <a ..&attrs>
            {Lazy::new(|s| render_item_content(item, ctx, initials, s))}
        </a>
    }
    .render_to(sink);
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
    let label_class = ElementKind::NAV_ITEM_LABEL.default_classes();
    view! {
        <span class={label_class}>{&text}</span>
    }
    .render_to(sink);
    if let Some(badge) = &item.badge {
        badge.render(ctx, item.item_key(), sink);
    }
}
