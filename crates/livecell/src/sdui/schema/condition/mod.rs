//! 字段联动条件。同一份声明在服务端按合并视图求值（决定渲染态、校验与提交面），在浏览器写成字段根的 `x-show` 表达式，切换不必往返。表达式只用 Alpine CSP 子集。

#[cfg(test)]
mod tests;

use super::ClosureCtx;
use super::validation::{is_empty_value, loose_eq};
use crate::sdui::value::{cell_text, is_truthy};
use serde_json::Value;

/// 字段联动条件，从 `Condition::field(路径)` 起手，用 `and`、`or`、`not` 组合。路径与 `ClosureCtx::get` 同一规则：Repeater 条目里的相对路径按条目作用域限定。
#[derive(Clone, Debug, PartialEq)]
pub struct Condition(Node);

#[derive(Clone, Debug, PartialEq)]
enum Node {
    Eq {
        path: String,
        value: Value,
    },
    Filled(String),
    Checked(String),
    Cmp {
        path: String,
        op: &'static str,
        rhs: f64,
    },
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
        holds(&self.0, ctx, true)
    }

    /// 仅用于浏览器端 `x-show` 初始显隐判断：服务端不因此增删节点或改变必填/选项，不登记为服务端联动依赖。
    pub(crate) fn matches_for_x_show(&self, ctx: &ClosureCtx<'_>) -> bool {
        holds(&self.0, ctx, false)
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

    /// 数值大于 `rhs`。`gt`、`ge`、`lt`、`le` 只认数值与十进制数字字符串（首尾空白忽略）；
    /// 缺席、空串、纯空白、布尔、数组与非数字（含 `NaN`、`inf`）一律不成立，`lt` 与 `le` 也一样。
    pub fn gt(self, rhs: f64) -> Condition {
        self.cmp(">", rhs)
    }

    pub fn ge(self, rhs: f64) -> Condition {
        self.cmp(">=", rhs)
    }

    pub fn lt(self, rhs: f64) -> Condition {
        self.cmp("<", rhs)
    }

    pub fn le(self, rhs: f64) -> Condition {
        self.cmp("<=", rhs)
    }

    fn cmp(self, op: &'static str, rhs: f64) -> Condition {
        assert!(rhs.is_finite(), "Condition 数值比较的右值必须是有限数");
        Condition(Node::Cmp {
            path: self.path,
            op,
            rhs,
        })
    }
}

/// 取值按数字读：数值本身，或去掉首尾空白后能解析成有限十进制数的字符串；其余为 `None`。
fn number(value: Option<&Value>) -> Option<f64> {
    let parsed = match value? {
        Value::Number(number) => number.as_f64()?,
        Value::String(text) => text.trim().parse::<f64>().ok()?,
        _ => return None,
    };
    parsed.is_finite().then_some(parsed)
}

fn holds(node: &Node, ctx: &ClosureCtx<'_>, track: bool) -> bool {
    let read = |path: &str| if track { ctx.get(path) } else { ctx.peek(path) };
    match node {
        Node::Eq { path, value } => loose_eq(read(path), value),
        Node::Filled(path) => !is_empty_value(read(path)),
        Node::Checked(path) => is_truthy(read(path)),
        Node::Cmp { path, op, rhs } => number(read(path)).is_some_and(|actual| match *op {
            ">" => actual > *rhs,
            ">=" => actual >= *rhs,
            "<" => actual < *rhs,
            _ => actual <= *rhs,
        }),
        Node::All(nodes) => nodes.iter().all(|node| holds(node, ctx, track)),
        Node::Any(nodes) => nodes.iter().any(|node| holds(node, ctx, track)),
        Node::Not(inner) => !holds(inner, ctx, track),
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
        Node::Cmp { path, op, rhs } => {
            // `n - n === 0` 同时挡住 NaN 与 Infinity，空白串先排除，否则 `+'  '` 会变成 0。
            let text = format!("({0} == null ? '' : {0} + '')", read(path, ctx));
            format!("({text}.trim() !== '' && +{text} - +{text} === 0 && +{text} {op} {rhs})")
        }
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
