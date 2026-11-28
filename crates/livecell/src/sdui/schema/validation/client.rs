//! 规则里能在浏览器先判定的部分。只有与服务端判定逐字等价的规则才下发：条件必填依赖其他字段的当前值，浏览器不会重算，留给服务端；`regex` 只在 pattern 能原样当 JS RegExp 用时下发。

use super::{pattern, Rule, RuleKind, ALPHA_DASH_PATTERN, ALPHA_NUM_PATTERN, ALPHA_PATTERN};
use serde_json::{Number, Value};

/// 一条下发给浏览器的判定：规则名与参数，规则名取自 `data-livecell-rules` 的固定集合。
pub(crate) type ClientCheck = (&'static str, Option<Value>);

impl Rule {
    /// 本条规则下发给浏览器的判定，没有对应判定的规则返回空。`between` 展开成 `min` 与 `max` 两项，共用同一条文案。
    pub(crate) fn client_checks(&self) -> Vec<ClientCheck> {
        match &self.kind {
            RuleKind::Required => vec![("required", None)],
            RuleKind::MinLength(min) => vec![("min_length", Some(Value::from(*min)))],
            RuleKind::MaxLength(max) => vec![("max_length", Some(Value::from(*max)))],
            RuleKind::MinValue(min) => bound("min", *min).into_iter().collect(),
            RuleKind::MaxValue(max) => bound("max", *max).into_iter().collect(),
            RuleKind::Between(min, max) => [bound("min", *min), bound("max", *max)]
                .into_iter()
                .flatten()
                .collect(),
            RuleKind::Email => vec![("email", None)],
            RuleKind::Url => vec![("url", None)],
            RuleKind::Numeric => vec![("numeric", None)],
            RuleKind::Integer => vec![("integer", None)],
            RuleKind::Pattern { pattern, .. } => portable(pattern).into_iter().collect(),
            RuleKind::Alpha => portable(ALPHA_PATTERN).into_iter().collect(),
            RuleKind::AlphaNum => portable(ALPHA_NUM_PATTERN).into_iter().collect(),
            RuleKind::AlphaDash => portable(ALPHA_DASH_PATTERN).into_iter().collect(),
            _ => Vec::new(),
        }
    }
}

fn portable(source: &str) -> Option<ClientCheck> {
    pattern::portable(source).then(|| ("pattern", Some(Value::from(source))))
}

/// 整数取值写成 JSON 整数，与作者的写法一致；非有限数在服务端永远判不通过，浏览器无法表达，不下发。
fn bound(name: &'static str, value: f64) -> Option<ClientCheck> {
    let number = if value.fract() == 0.0 && value.abs() < 1e15 {
        Number::from(value as i64)
    } else {
        Number::from_f64(value)?
    };
    Some((name, Some(Value::Number(number))))
}
