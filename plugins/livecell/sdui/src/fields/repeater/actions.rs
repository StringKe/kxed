//! Repeater 的条目按钮。`$field.*` 由 runtime 直接改 store，自定义动作名则转发给组件，
//! 两者的参数形状不同，因此每个按钮都按动作名分支。

use super::{ItemPlan, RepeaterLayout};
use crate::schema::{Closure, ClosureCtx, ElementKind};
use crate::{Html, HtmlButton, HtmlDiv, ToHtml};
use serde_json::{json, Value};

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
/// `$field.*` 按钮带条目身份，服务端按身份在应用时的合并视图里找条目，同一次渲染上的第二次点击不会落到移了位的别条上。
pub(super) struct ItemActions<'a> {
    pub reorder: String,
    pub delete: String,
    pub add: String,
    /// `ClosureCtx::item_path` 换算后的字段名，只进 `$field.*` 参数。
    pub name: String,
    pub index: usize,
    pub key: &'a str,
    pub identity: Option<Value>,
}

impl ItemActions<'_> {
    pub(super) fn render(&self, plan: &ItemPlan, kind: ElementKind, ctx: &ClosureCtx<'_>) -> Html {
        let mut actions = HtmlDiv::new().class(kind.default_classes());
        if plan.reorderable && self.index > 0 {
            actions = actions.child(self.step(-1, &ctx.sdui("sdui-move-up")));
        }
        if plan.reorderable && self.index + 1 < plan.count {
            actions = actions.child(self.step(1, &ctx.sdui("sdui-move-down")));
        }
        if plan.cloneable {
            actions = actions.child(self.clone_button(&ctx.sdui("sdui-clone")));
        }
        if plan.deletable {
            actions = actions.child(self.remove(&ctx.sdui("sdui-remove")));
        }
        actions.to_html()
    }

    fn step(&self, direction: i8, label: &str) -> HtmlButton {
        let params = if self.reorder.starts_with("$field.") {
            self.located(vec![json!(direction)])
        } else {
            json!([self.index, self.key, direction])
        };
        button(label, &self.reorder, &params)
    }

    fn remove(&self, label: &str) -> HtmlButton {
        let params = if self.delete.starts_with("$field.") {
            self.located(Vec::new())
        } else {
            json!([self.index, self.key, 0])
        };
        button(label, &self.delete, &params).class(ElementKind::REPEATER_REMOVE.default_classes())
    }

    /// 新增动作是 `$field.*` 时复制交给 `$field.duplicate`：副本取应用那一刻的条目值与渲染登记的字段，
    /// 而不是渲染时写进按钮的快照。自定义动作仍收到下标与 key，由组件自己找回记录。
    fn clone_button(&self, label: &str) -> HtmlButton {
        if self.add.starts_with("$field.") {
            let params = self.located(Vec::new());
            return button(label, crate::FIELD_DUPLICATE, &params);
        }
        button(label, &self.add, &json!([self.index, self.key]))
    }

    /// `[name, index, ...extra, identity?]`：下标是渲染时的位置，身份让服务端在位置变了时找回条目。
    fn located(&self, extra: Vec<Value>) -> Value {
        let mut params = vec![json!(self.name), json!(self.index)];
        params.extend(extra);
        params.extend(self.identity.clone());
        Value::Array(params)
    }
}

pub(super) fn add_button(
    action: &str,
    name: &str,
    label: &str,
    layout: RepeaterLayout,
    ctx: &ClosureCtx<'_>,
) -> HtmlButton {
    // 一维数组要推标量：`$field.add` 收到字符串会当成 block kind 建对象，因此传 null。
    let params = match (action.starts_with("$field."), layout) {
        (true, RepeaterLayout::Simple) => json!([ctx.item_path(name), Value::Null]),
        (true, _) => json!([ctx.item_path(name)]),
        (false, _) => json!([name]),
    };
    HtmlButton::new()
        .class(ElementKind::REPEATER_ADD.default_classes())
        .r#type("button")
        .data("livecell-click", action)
        .data("livecell-params", encode(&params))
        .child(Html::text(label))
}

/// 折叠开关只切 Alpine 局部状态，不发请求：展开与否是一次性 UI 状态。
pub(super) fn toggle_button(ctx: &ClosureCtx<'_>) -> HtmlButton {
    HtmlButton::new()
        .r#type("button")
        .class(ElementKind::REPEATER_TOGGLE.default_classes())
        .attr("x-on:click", "open=!open")
        .attr(":aria-expanded", "open")
        .aria("label", ctx.sdui("sdui-repeater-toggle-item"))
        .child(Html::text(&ctx.sdui("sdui-toggle")))
}

fn button(label: &str, action: &str, params: &Value) -> HtmlButton {
    HtmlButton::new()
        .r#type("button")
        .aria("label", label)
        .data("livecell-click", action)
        .data("livecell-params", encode(params))
        .child(Html::text(label))
}

fn encode(params: &Value) -> String {
    serde_json::to_string(params).expect("repeater action params serialize")
}
