//! 字段联动条件。同一份声明在服务端按合并视图求值（决定渲染态、校验与提交面），在浏览器写成字段根的 `x-show` 表达式，切换不必往返。表达式只用 Alpine CSP 子集。

#[cfg(test)]
mod tests;

use super::validation::{is_empty_value, loose_eq};
use super::ClosureCtx;
use crate::sdui::value::{cell_text, is_truthy};
use serde_json::Value;

/// 字段联动条件，从 `Condition::field(路径)` 起手，用 `and`、`or`、`not` 组合。路径与 `ClosureCtx::get` 同一规则：Repeater 条目里的相对路径按条目作用域限定。
#[derive(Clone, Debug, PartialEq)]
pub struct Condition(Node);

#[derive(Clone, Debug, PartialEq)]
enum Node {
    Eq { path: String, value: Value },
    Filled(String),
    Checked(String),
    All(Vec<Node>),
    Any(Vec<Node>),
    Not(Box<Node>),
}

/// `Condition::field` 的返回值，选定一个字段后接比较方法得到 `Condition`。
#[derive(Clone, Debug)]
pub struct ConditionField {
    path: String,
}

impl Condition {
    pub fn field(path: impl Into<String>) -> ConditionField {
        ConditionField { path: path.into() }
    }

    pub fn and(self, other: Condition) -> Self {
        match self.0 {
            Node::All(mut nodes) => {
                nodes.push(other.0);
                Self(Node::All(nodes))
            }
            node => Self(Node::All(vec![node, other.0])),
        }
    }

    pub fn or(self, other: Condition) -> Self {
        match self.0 {
            Node::Any(mut nodes) => {
                nodes.push(other.0);
                Self(Node::Any(nodes))
            }
            node => Self(Node::Any(vec![node, other.0])),
        }
    }

    pub fn not(&self) -> Self {
        Self(Node::Not(Box::new(self.0.clone())))
    }

    /// 按 `ctx` 的合并视图求值，与浏览器端表达式的取值规则一致。
    pub fn matches(&self, ctx: &ClosureCtx<'_>) -> bool {
        holds(&self.0, ctx)
    }

    /// 字段根 `x-show` 的表达式。字段路径换成条目身份，与控件的 `field:` 目标同一规则。
    pub(crate) fn expression(&self, ctx: &ClosureCtx<'_>) -> String {
        render(&self.0, ctx)
    }
}

impl ConditionField {
    /// 取值等于 `value`。比较是宽松的：`"1"` 等于 `1`，布尔按真值集合比较。
    pub fn eq(self, value: impl Into<Value>) -> Condition {
        Condition(Node::Eq {
            path: self.path,
            value: value.into(),
        })
    }

    pub fn ne(self, value: impl Into<Value>) -> Condition {
        self.eq(value).not()
    }

    /// 取值等于其中任一项，空集合恒为假。
    pub fn is_in(&self, values: impl IntoIterator<Item = impl Into<Value>>) -> Condition {
        let nodes = values
            .into_iter()
            .map(|value| Node::Eq {
                path: self.path.clone(),
                value: value.into(),
            })
            .collect();
        Condition(Node::Any(nodes))
    }

    /// 取值非空：缺席、`null`、只含空白的字符串与空数组算空，`false` 与 `0` 不算空。
    pub fn filled(self) -> Condition {
        Condition(Node::Filled(self.path))
    }

    pub fn blank(self) -> Condition {
        self.filled().not()
    }

    /// 取值为真：`true`、`on`、`yes` 与非零数值。
    pub fn checked(self) -> Condition {
        Condition(Node::Checked(self.path))
    }
}

fn holds(node: &Node, ctx: &ClosureCtx<'_>) -> bool {
    match node {
        Node::Eq { path, value } => loose_eq(ctx.get(path), value),
        Node::Filled(path) => !is_empty_value(ctx.get(path)),
        Node::Checked(path) => is_truthy(ctx.get(path)),
        Node::All(nodes) => nodes.iter().all(|node| holds(node, ctx)),
        Node::Any(nodes) => nodes.iter().any(|node| holds(node, ctx)),
        Node::Not(inner) => !holds(inner, ctx),
    }
}

fn render(node: &Node, ctx: &ClosureCtx<'_>) -> String {
    match node {
        Node::Eq { path, value } => {
            let read = read(path, ctx);
            match value {
                Value::Bool(true) => truthy(&read),
                Value::Bool(false) => format!("({read} != null && !{})", truthy(&read)),
                other => format!(
                    "(({read} == null ? '' : {read} + '') === {})",
                    literal(&cell_text(Some(other)))
                ),
            }
        }
        Node::Filled(path) => {
            let read = read(path, ctx);
            format!("({read} != null && ({read} + '').trim() !== '')")
        }
        Node::Checked(path) => truthy(&read(path, ctx)),
        Node::All(nodes) => join(nodes, " && ", "true", ctx),
        Node::Any(nodes) => join(nodes, " || ", "false", ctx),
        Node::Not(inner) => format!("!{}", render(inner, ctx)),
    }
}

fn join(nodes: &[Node], operator: &str, empty: &str, ctx: &ClosureCtx<'_>) -> String {
    if nodes.is_empty() {
        return empty.to_string();
    }
    let parts: Vec<String> = nodes.iter().map(|node| render(node, ctx)).collect();
    format!("({})", parts.join(operator))
}

fn read(path: &str, ctx: &ClosureCtx<'_>) -> String {
    format!("$get({})", literal(&ctx.item_path(&ctx.qualify(path))))
}

/// 与 `is_truthy` 同一套真值：小写 `true`、`on`、`yes` 与非零数值（布尔 `true` 转数值为 1）。
fn truthy(read: &str) -> String {
    format!(
        "({read} === 'true' || {read} === 'on' || {read} === 'yes' || +{read} > 0 || +{read} < 0)"
    )
}

/// JS 字符串字面量。属性层负责 HTML 转义，这里只处理 JS 的转义，表达式因此不会被取值截断。
fn literal(text: &str) -> String {
    let mut quoted = String::with_capacity(text.len() + 2);
    quoted.push('\'');
    for character in text.chars() {
        match character {
            '\\' => quoted.push_str("\\\\"),
            '\'' => quoted.push_str("\\'"),
            '\n' => quoted.push_str("\\n"),
            '\r' => quoted.push_str("\\r"),
            '\t' => quoted.push_str("\\t"),
            control if control.is_control() || matches!(control, '\u{2028}' | '\u{2029}') => {
                quoted.push_str(&format!("\\u{:04x}", control as u32));
            }
            other => quoted.push(other),
        }
    }
    quoted.push('\'');
    quoted
}
