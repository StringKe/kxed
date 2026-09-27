//! Repeater 的条目按钮。`$field.*` 由 runtime 直接改 store，自定义动作名则转发给组件，
//! 两者的参数形状不同，因此每个按钮都按动作名分支。

use super::{ItemPlan, RepeaterLayout};
use crate::schema::{Closure, ClosureCtx, ElementKind};
use crate::{Html, HtmlButton, HtmlDiv, ToHtml};
use serde_json::{json, Map, Value};

pub(super) fn action_name(
    action: &Option<Closure<String>>,
    default: &str,
    ctx: &ClosureCtx<'_>,
) -> String {
    action
        .as_ref()
        .map_or_else(|| default.to_string(), |action| action.get(ctx))
}

/// 一条 item 的全部按钮。上移下移在边界处自动消失，删除受 `min_items` 约束。
pub(super) struct ItemActions<'a> {
    pub reorder: String,
    pub delete: String,
    pub add: String,
    pub name: &'a str,
    pub index: usize,
    pub key: &'a str,
    pub payload: Option<Value>,
}

impl ItemActions<'_> {
    pub(super) fn render(&self, plan: &ItemPlan, kind: ElementKind) -> Html {
        let mut actions = HtmlDiv::new().class(kind.default_classes());
        if plan.reorderable && self.index > 0 {
            actions = actions.child(self.step(-1, "Move up"));
        }
        if plan.reorderable && self.index + 1 < plan.count {
            actions = actions.child(self.step(1, "Move down"));
        }
        if plan.cloneable {
            actions = actions.child(self.clone_button(plan));
        }
        if plan.deletable {
            actions = actions.child(self.remove());
        }
        actions.to_html()
    }

    fn step(&self, direction: i8, label: &str) -> HtmlButton {
        item_action(
            &self.reorder,
            label,
            self.name,
            self.index,
            self.key,
            direction,
        )
    }

    fn remove(&self) -> HtmlButton {
        item_action(&self.delete, "Remove", self.name, self.index, self.key, 0)
    }

    /// 复制走的是新增动作：runtime 的 `$field.add` 收到对象会补一个新 `id`，
    /// 因此必须先剥掉原 `id`，否则两条记录共用一个 morph 键。payload 只含本条渲染过的字段。
    fn clone_button(&self, plan: &ItemPlan) -> HtmlButton {
        let params = if self.add.starts_with("$field.") {
            let rendered = plan.clones.project(self.index, self.payload.as_ref());
            json!([self.name, without_identity(rendered.as_ref())])
        } else {
            json!([self.index, self.key])
        };
        button("Clone", &self.add, &params)
    }
}

pub(super) fn add_button(
    action: &str,
    name: &str,
    label: &str,
    layout: RepeaterLayout,
) -> HtmlButton {
    // 一维数组要推标量：`$field.add` 收到字符串会当成 block kind 建对象，因此传 null。
    let params = match (action.starts_with("$field."), layout) {
        (true, RepeaterLayout::Simple) => json!([name, Value::Null]),
        _ => json!([name]),
    };
    HtmlButton::new()
        .class(ElementKind::REPEATER_ADD.default_classes())
        .r#type("button")
        .data("livecell-click", action)
        .data("livecell-params", encode(&params))
        .child(Html::text(label))
}

/// 折叠开关只切 Alpine 局部状态，不发请求：展开与否是一次性 UI 状态。
pub(super) fn toggle_button() -> HtmlButton {
    HtmlButton::new()
        .r#type("button")
        .class(ElementKind::REPEATER_TOGGLE.default_classes())
        .attr("x-on:click", "open=!open")
        .attr(":aria-expanded", "open")
        .aria("label", "Toggle item")
        .child(Html::text("Toggle"))
}

fn item_action(
    action: &str,
    label: &str,
    name: &str,
    index: usize,
    key: &str,
    direction: i8,
) -> HtmlButton {
    let params = if action.starts_with("$field.") {
        json!([name, index, direction])
    } else {
        json!([index, key, direction])
    };
    button(label, action, &params)
}

fn button(label: &str, action: &str, params: &Value) -> HtmlButton {
    HtmlButton::new()
        .r#type("button")
        .aria("label", label)
        .data("livecell-click", action)
        .data("livecell-params", encode(params))
        .child(Html::text(label))
}

fn without_identity(payload: Option<&Value>) -> Value {
    match payload {
        Some(Value::Object(entries)) => Value::Object(
            entries
                .iter()
                .filter(|(key, _)| key.as_str() != "id")
                .map(|(key, value)| (key.clone(), value.clone()))
                .collect::<Map<String, Value>>(),
        ),
        _ => json!({}),
    }
}

fn encode(params: &Value) -> String {
    serde_json::to_string(params).expect("repeater action params serialize")
}
