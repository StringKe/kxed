//! Builder 块操作按钮的定位参数。

use crate::sdui::{Html, HtmlButton};
use serde_json::{json, Value};

/// 一块的定位信息。`$field.*` 带路径、下标与块身份，服务端按身份在应用时的合并视图里找块；自定义动作则需要 key 与 kind 才能自己找回记录。
pub(super) struct BlockTarget<'a> {
    /// 整组共用的集合目标 `BlockPlan::target`。
    pub(super) name: &'a str,
    pub(super) index: usize,
    pub(super) key: &'a str,
    pub(super) kind: &'a str,
    pub(super) identity: Option<Value>,
}

impl BlockTarget<'_> {
    pub(super) fn step(&self, action: &str, label: &str, direction: i8) -> HtmlButton {
        let params = if action.starts_with("$field.") {
            self.located(vec![json!(direction)])
        } else {
            json!([self.index, self.key, self.kind, direction])
        };
        button(label, action, &params)
    }

    pub(super) fn remove(&self, action: &str, label: &str) -> HtmlButton {
        let params = if action.starts_with("$field.") {
            self.located(Vec::new())
        } else {
            json!([self.index, self.key, self.kind, 0])
        };
        button(label, action, &params)
    }

    /// 新增动作是 `$field.*` 时复制交给 `$field.duplicate`，副本取应用那一刻的块值，登记的字段里带 `kind`。
    pub(super) fn clone_button(&self, action: &str, label: &str) -> HtmlButton {
        if action.starts_with("$field.") {
            return button(
                label,
                crate::sdui::FIELD_DUPLICATE,
                &self.located(Vec::new()),
            );
        }
        button(label, action, &json!([self.index, self.key, self.kind]))
    }

    fn located(&self, extra: Vec<Value>) -> Value {
        let mut params = vec![json!(self.name), json!(self.index)];
        params.extend(extra);
        params.extend(self.identity.clone());
        Value::Array(params)
    }
}

fn button(label: &str, action: &str, params: &Value) -> HtmlButton {
    HtmlButton::new()
        .r#type("button")
        .aria("label", label)
        .data("livecell-click", action)
        .data("livecell-params", encode(params))
        .child(Html::text(label))
}

pub(super) fn encode(params: &Value) -> String {
    serde_json::to_string(params).expect("builder action params serialize")
}
