//! 分组入口上的状态点：条目的角标藏在收起的侧栏分组或顶栏下拉里时，入口上留一个点，提示里面有待处理的事项。
//! 点只是提示，数字仍在条目上；读屏用户展开后读到条目自己的角标，因此点对辅助技术隐藏。

use super::resolved::{ResolvedGroup, ResolvedItem};
use crate::sdui::schema::{ClosureCtx, Color};
use crate::sdui::{RenderSink, RenderSsr, view};

/// 分组（含子分组）里第一个此刻有内容的可见角标的颜色。
pub(crate) fn group_badge_color(group: &ResolvedGroup, ctx: &ClosureCtx<'_>) -> Option<Color> {
    items_badge_color(&group.items, ctx).or_else(|| {
        group
            .groups
            .iter()
            .find_map(|sub| group_badge_color(sub, ctx))
    })
}

/// 条目（含子条目）里第一个此刻有内容的可见角标的颜色。
pub(crate) fn items_badge_color(items: &[ResolvedItem], ctx: &ClosureCtx<'_>) -> Option<Color> {
    items
        .iter()
        .filter(|item| item.is_visible(ctx))
        .find_map(|item| {
            item.badge
                .as_ref()
                .and_then(|badge| badge.text(ctx).map(|_| badge.color.get(ctx)))
                .or_else(|| items_badge_color(&item.children, ctx))
        })
}

pub(crate) fn render_pending_dot(color: Color, sink: &mut RenderSink<'_>) {
    let class = format!("kxed-nav-pending kxed-badge {}", color.class());
    view! {
        <span class={&class} data-variant="filled" aria-hidden="true"></span>
    }
    .render_to(sink);
}
