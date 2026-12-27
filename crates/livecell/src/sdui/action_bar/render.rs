//! ActionBar 的 DOM：`role="group"` 外壳，依次是 `aria-live` 数量、全选按钮、分隔线、批量动作区与清除选择的关闭键。

use super::{
    ACTION_BAR, ACTION_BAR_ACTIONS, ACTION_BAR_COUNT, ACTION_BAR_DIVIDER, ActionBar,
    action_bar_style,
};
use crate::sdui::schema::{ClosureCtx, ElementKind, PositionDefault, Size, Variant};
use crate::sdui::{
    AttrBag, AttrBagExt, CloseVariant, Color, Lazy, RenderSink, RenderSsr, close_button,
    push_assets, push_style,
};
use serde_json::{Value, json};

pub(super) fn render(bar: &ActionBar, ctx: &ClosureCtx<'_>, sink: &mut RenderSink<'_>) {
    if bar.selected.is_empty() {
        return;
    }
    let count = bar.selected.len();
    let available = bar
        .select_all
        .as_ref()
        .map_or(count, |(_, available)| *available);
    let root = json!({"selected": bar.selected, "count": count, "available": available});
    let root_ctx = ctx.for_record(&root);
    let rctx = &root_ctx;

    let mut attrs = AttrBag::new()
        .class(ACTION_BAR.default_classes())
        .class(bar.position.class())
        .role("group")
        .aria("label", bar.texts.label.get(rctx))
        .data("livecell-key", format!("action-bar:{}", bar.target));
    let close_on_escape = bar.close_on_escape.get(rctx);
    if close_on_escape {
        attrs = attrs.data("kxed-close-on-escape", "true");
    }

    let selected_text = bar.texts.selected.get(rctx);
    let body = Lazy::new(|sink: &mut RenderSink<'_>| {
        if let Some((value, available)) = &bar.select_all
            && count < *available
        {
            write_select_all(bar, value, &bar.texts.select_all.get(rctx), sink);
        }
        let [before, after] = &bar.around_actions;
        if bar.actions.is_some() || !before.is_empty() || !after.is_empty() {
            let divider = ACTION_BAR_DIVIDER.default_classes();
            crate::view! {
                <div class={divider} role="separator" aria-orientation="vertical"></div>
            }
            .render_to(sink);
            let actions_body = Lazy::new(|s: &mut RenderSink<'_>| {
                s.buf.push_raw(before);
                if let Some(actions) = &bar.actions {
                    let actions_ctx = (*rctx).at_position(PositionDefault::ACTION_BAR);
                    actions.get(&actions_ctx).render(&actions_ctx, s);
                }
                s.buf.push_raw(after);
            });
            crate::view! {
                <div class={ACTION_BAR_ACTIONS.default_classes()}>{actions_body}</div>
            }
            .render_to(sink);
        }
        write_close(bar, close_on_escape, rctx, sink);
    });

    crate::view! {
        <div ..attrs>
            <span class={ACTION_BAR_COUNT.default_classes()} aria-live="polite" aria-atomic="true">
                {selected_text}
            </span>
            {body}
        </div>
    }
    .render_to(sink);

    push_style(sink, action_bar_style());
    crate::sdui::bundles::push_ui_extras(sink);
    push_assets(sink, &bar.assets);
}

/// 全选与清除都经 `data-livecell-update` 发到选中路径：`field:` 目标既写 store 又送到组件 event，Table 因此能在应用时解析整页意图并解除失效标记。
fn update_attrs(bar: &ActionBar, value: &Value) -> AttrBag {
    AttrBag::new()
        .data("livecell-update", &bar.target)
        .data("livecell-update-value", value.to_string())
}

fn write_select_all(bar: &ActionBar, value: &Value, label: &str, sink: &mut RenderSink<'_>) {
    let attrs = update_attrs(bar, value)
        .class(ElementKind::BUTTON.default_classes())
        .class(Color::Gray.class())
        .class(Variant::Subtle.class())
        .data(Size::DATA, Size::CompactSm.name())
        .attr("type", "button");
    crate::view! {
        <button ..attrs>{label}</button>
    }
    .render_to(sink);
}

/// Escape 由浏览器端点击这个键实现，所以不显示关闭键又开了 Escape 时仍输出一个隐藏键。
fn write_close(
    bar: &ActionBar,
    close_on_escape: bool,
    ctx: &ClosureCtx<'_>,
    sink: &mut RenderSink<'_>,
) {
    let shown = !bar.without_close_button.get(ctx);
    if !shown && !close_on_escape {
        return;
    }
    let attrs = update_attrs(bar, &Value::Array(Vec::new())).class("kxed-action-bar-close");
    if shown {
        let label = bar.texts.clear.get(ctx);
        close_button(label, Size::Md, CloseVariant::Subtle, attrs).render_to(sink);
    } else {
        crate::view! {
            <button ..attrs type="button" hidden></button>
        }
        .render_to(sink);
    }
}
