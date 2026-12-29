//! 字段联动条件。同一份声明在服务端按合并视图求值（决定渲染态、校验与提交面），另以 JSON 写进元素的 `data-kxed-when`，由浏览器的 `$when` 求值，切换不必往返。
//! 两侧的取值规则由同一份样例 `web/tests/fixtures/condition-cases.json` 锁定。

#[cfg(test)]
mod tests;

use super::ClosureCtx;
use super::validation::{is_empty_value, loose_eq};
use crate::sdui::value::{cell_text, is_truthy};
use crate::sdui::{AttrBag, AttrBagExt};
use serde_json::{Value, json};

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

    /// 按 `ctx` 的合并视图求值，与浏览器端的取值规则一致。
    pub fn matches(&self, ctx: &ClosureCtx<'_>) -> bool {
        holds(&self.0, ctx, true)
    }

    /// 仅用于浏览器端 `x-show` 初始显隐判断：服务端不因此增删节点或改变必填/选项，不登记为服务端联动依赖。
    pub(crate) fn matches_for_x_show(&self, ctx: &ClosureCtx<'_>) -> bool {
        holds(&self.0, ctx, false)
    }

    /// 元素在浏览器里按条件显隐：`$when` 求值元素自己的 `data-kxed-when`，元素须在 Alpine 作用域内。
    /// 字段路径换成条目身份，与控件的 `field:` 目标同一规则。
    pub(crate) fn toggle(&self, attrs: AttrBag, ctx: &ClosureCtx<'_>) -> AttrBag {
        attrs
            .data("kxed-when", encode(&self.0, ctx).to_string())
            .attr("x-show", "$when")
    }
}

impl ConditionField {
    /// 取值等于 `value`。`value` 是字符串时比文本；是数字时比数值，`"1"`、`"1.0"` 与 `1.0` 都等于 `1`；是布尔时按真值集合比较，缺席恒为假。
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

    /// 取值非空：缺席、`null`、只含空白的字符串、空数组与空对象算空，`false` 与 `0` 不算空。
    pub fn filled(self) -> Condition {
        Condition(Node::Filled(self.path))
    }

    pub fn blank(self) -> Condition {
        self.filled().not()
    }

    /// 取值为真：`true`、`on`、`yes`（不分大小写，首尾空白忽略）与非零数值。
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

/// 期望值按数值再比一次时用的数，不是数字时为 `None`。JSON 的 `1.0` 到浏览器里就是 `1`，只比文本两侧对不上。
/// 超出双精度安全范围的整数会被舍入成相邻的编号，只比文本。
fn comparable(expected: &Value) -> Option<f64> {
    const MAX_SAFE_INTEGER: f64 = 9_007_199_254_740_991.0;
    expected
        .as_f64()
        .filter(|parsed| expected.is_f64() || parsed.abs() <= MAX_SAFE_INTEGER)
}

fn equals(actual: Option<&Value>, expected: &Value) -> bool {
    loose_eq(actual, expected)
        || comparable(expected).is_some_and(|expected| number(actual) == Some(expected))
}

fn holds(node: &Node, ctx: &ClosureCtx<'_>, track: bool) -> bool {
    let read = |path: &str| if track { ctx.get(path) } else { ctx.peek(path) };
    match node {
        Node::Eq { path, value } => equals(read(path), value),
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

/// 浏览器端 `runtime/behavior/condition.ts` 读的条件树。
fn encode(node: &Node, ctx: &ClosureCtx<'_>) -> Value {
    let target = |path: &str| ctx.item_path(&ctx.qualify(path));
    let list =
        |nodes: &[Node]| -> Vec<Value> { nodes.iter().map(|node| encode(node, ctx)).collect() };
    match node {
        Node::Eq { path, value } if value.is_boolean() => json!(["eq", target(path), value]),
        Node::Eq { path, value } => {
            let text = cell_text(Some(value));
            if comparable(value).is_some() {
                json!(["eq", target(path), text, value])
            } else {
                json!(["eq", target(path), text])
            }
        }
        Node::Filled(path) => json!(["filled", target(path)]),
        Node::Checked(path) => json!(["checked", target(path)]),
        Node::Cmp { path, op, rhs } => json!([op, target(path), rhs]),
        Node::All(nodes) => json!(["and", list(nodes)]),
        Node::Any(nodes) => json!(["or", list(nodes)]),
        Node::Not(inner) => json!(["not", encode(inner, ctx)]),
    }
}
