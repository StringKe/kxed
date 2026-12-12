//! ActionBar 的 DOM：`role="toolbar"` 外壳、`aria-live` 数量、全选与清除两个意图按钮、批量动作区。

use super::{action_bar_style, ActionBar, ACTION_BAR, ACTION_BAR_ACTIONS, ACTION_BAR_COUNT};
use crate::sdui::schema::{ClosureCtx, ElementKind, Size, Variant};
use crate::sdui::{push_assets, push_style, write_el, AttrBag, AttrBagExt, Color, RenderSink};
use serde_json::{json, Value};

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

    let count_attrs = AttrBag::new()
        .class(ACTION_BAR_COUNT.default_classes())
        .aria("live", "polite")
        .aria("atomic", "true");

    write_el(sink, "div", &attrs, |sink| {
        write_el(sink, "span", &count_attrs, |sink| {
            sink.buf.push_escaped(&bar.texts.selected.get(rctx));
        });
        if let Some((value, available)) = &bar.select_all {
            if count < *available {
                let label = bar.texts.select_all.get(rctx);
                write_intent_button(&bar.target, value, &label, sink);
            }
        }
        let clear = bar.texts.clear.get(rctx);
        write_intent_button(&bar.target, &Value::Array(Vec::new()), &clear, sink);
        if let Some(actions) = &bar.actions {
            let actions_attrs = AttrBag::new().class(ACTION_BAR_ACTIONS.default_classes());
            write_el(sink, "div", &actions_attrs, |sink| {
                actions.get(rctx).render(rctx, sink);
            });
        }
    });

    push_style(sink, action_bar_style());
    push_assets(sink, &bar.assets);
}

/// 全选与清除都经 `data-livecell-update` 发到选中路径：`field:` 目标既写 store 又送到组件 event，Table 因此能在应用时解析整页意图并解除失效标记。
fn write_intent_button(target: &str, value: &Value, label: &str, sink: &mut RenderSink<'_>) {
    let mut attrs = AttrBag::new()
        .class(ElementKind::BUTTON.default_classes())
        .class(Color::Default.class())
        .data(Size::DATA, "sm")
        .attr("type", "button")
        .data("livecell-update", target)
        .data("livecell-update-value", value.to_string());
    if let Some(variant) = Variant::Ghost.class() {
        attrs = attrs.class(variant);
    }
    write_el(sink, "button", &attrs, |sink| {
        sink.buf.push_escaped(label);
    });
}
