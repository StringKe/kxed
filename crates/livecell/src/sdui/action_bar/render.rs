//! ActionBar 的 DOM：`role="toolbar"` 外壳、`aria-live` 数量、全选与清除两个意图按钮、批量动作区。

use super::{ACTION_BAR, ACTION_BAR_ACTIONS, ACTION_BAR_COUNT, ActionBar, action_bar_style};
use crate::sdui::schema::{ClosureCtx, ElementKind, PositionDefault, Size, Variant};
use crate::sdui::{
    AttrBag, AttrBagExt, Color, Lazy, RenderSink, RenderSsr, push_assets, push_style,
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

    let attrs = AttrBag::new()
        .class(ACTION_BAR.default_classes())
        .class(bar.position.class())
        .role("toolbar")
        .aria("label", bar.texts.label.get(rctx))
        .data("livecell-key", format!("action-bar:{}", bar.target));

    let selected_text = bar.texts.selected.get(rctx);
    let body = Lazy::new(|sink: &mut RenderSink<'_>| {
        if let Some((value, available)) = &bar.select_all {
            if count < *available {
                let label = bar.texts.select_all.get(rctx);
                write_intent_button(&bar.target, value, &label, sink);
            }
        }
        let clear = bar.texts.clear.get(rctx);
        write_intent_button(&bar.target, &Value::Array(Vec::new()), &clear, sink);
        if let Some(actions) = &bar.actions {
            let actions_body = Lazy::new(|s: &mut RenderSink<'_>| {
                let actions_ctx = (*rctx).at_position(PositionDefault::ACTION_BAR);
                actions.get(&actions_ctx).render(&actions_ctx, s);
            });
            crate::view! {
                <div class={ACTION_BAR_ACTIONS.default_classes()}>{actions_body}</div>
            }
            .render_to(sink);
        }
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
    push_assets(sink, &bar.assets);
}

/// 全选与清除都经 `data-livecell-update` 发到选中路径：`field:` 目标既写 store 又送到组件 event，Table 因此能在应用时解析整页意图并解除失效标记。
fn write_intent_button(target: &str, value: &Value, label: &str, sink: &mut RenderSink<'_>) {
    let attrs = AttrBag::new()
        .class(ElementKind::BUTTON.default_classes())
        .class(Color::Gray.class())
        .class(Variant::Subtle.class())
        .data(Size::DATA, "sm")
        .attr("type", "button")
        .data("livecell-update", target)
        .data("livecell-update-value", value.to_string());
    crate::view! {
        <button ..attrs>{label}</button>
    }
    .render_to(sink);
}
