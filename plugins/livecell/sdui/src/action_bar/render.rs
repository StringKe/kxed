//! ActionBar 的 DOM：`role="toolbar"` 外壳、`aria-live` 数量、全选与清除两个意图按钮、批量动作区。

use super::{action_bar_style, ActionBar, ACTION_BAR, ACTION_BAR_ACTIONS, ACTION_BAR_COUNT};
use crate::schema::{ClosureCtx, ElementKind, Size, Variant};
use crate::{Color, Html, HtmlButton, HtmlDiv, HtmlSpan, ToHtml};
use serde_json::{json, Value};

pub(super) fn render(bar: &ActionBar, ctx: &ClosureCtx<'_>) -> Html {
    if bar.selected.is_empty() {
        return Html::default();
    }
    let count = bar.selected.len();
    let available = bar
        .select_all
        .as_ref()
        .map_or(count, |(_, available)| *available);
    let root = json!({"selected": bar.selected, "count": count, "available": available});
    let root_ctx = ctx.for_record(&root);
    let rctx = &root_ctx;
    let mut element = HtmlDiv::new()
        .class(ACTION_BAR.default_classes())
        .class(bar.position.class())
        .role("toolbar")
        .aria("label", bar.texts.label.get(rctx))
        .data("livecell-key", format!("action-bar:{}", bar.target))
        .child(
            HtmlSpan::new()
                .class(ACTION_BAR_COUNT.default_classes())
                .aria("live", "polite")
                .aria("atomic", "true")
                .child(Html::text(&bar.texts.selected.get(rctx))),
        );
    if let Some((value, available)) = &bar.select_all {
        if count < *available {
            let label = bar.texts.select_all.get(rctx);
            element = element.child(intent_button(&bar.target, value, &label));
        }
    }
    let clear = bar.texts.clear.get(rctx);
    element = element.child(intent_button(
        &bar.target,
        &Value::Array(Vec::new()),
        &clear,
    ));
    if let Some(actions) = &bar.actions {
        element = element.child(
            HtmlDiv::new()
                .class(ACTION_BAR_ACTIONS.default_classes())
                .child(actions.get(rctx).render(rctx)),
        );
    }
    element
        .to_html()
        .style(action_bar_style())
        .with_assets(&bar.assets)
}

/// 全选与清除都经 `$kxed.request.update` 发到选中路径：`field:` 目标既写 store 又送到组件 event，
/// Table 因此能在应用时解析整页意图并解除失效标记。
fn intent_button(target: &str, value: &Value, label: &str) -> Html {
    let params = json!([target, value]);
    let mut button = HtmlButton::new()
        .class(ElementKind::BUTTON.default_classes())
        .class(Color::Default.class())
        .class(Size::Small.class())
        .r#type("button")
        .attr("x-data", "{}")
        .attr(
            "x-on:click",
            format!("window.$kxed.request.update(...{params})"),
        )
        .child(Html::text(label));
    if let Some(variant) = Variant::Ghost.class() {
        button = button.class(variant);
    }
    button.to_html()
}
