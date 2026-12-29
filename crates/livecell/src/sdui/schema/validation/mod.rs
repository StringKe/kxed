//! 声明式校验规则。一条 `Rule` 同时回答三件事：映射成哪些 HTML 属性、服务端怎么判定、失败说什么。规则写在字段旁边，因此 HTML 约束与服务端判定不会各自漂移。

mod attributes;
mod batch;
mod check;
mod client;
mod formats;
mod pattern;
mod rules;
#[cfg(test)]
mod tests;

pub use batch::Validator;
pub(crate) use check::loose_eq;

use super::{Closure, ClosureCtx, IntoClosure};
use serde_json::Value;
use std::sync::Arc;

/// `required` 属性隐含规则文案的目录 key。字段没有显式声明 `Rule::required()` 时也用它。
pub const REQUIRED_MESSAGE: &str = "sdui-rule-required";

/// 字母类规则的 HTML pattern，与服务端判定共用同一份语法，两侧结论因此一致。
const ALPHA_PATTERN: &str = "[A-Za-z]+";
const ALPHA_NUM_PATTERN: &str = "[A-Za-z0-9]+";
const ALPHA_DASH_PATTERN: &str = "[A-Za-z0-9_\\-]+";

/// 自定义规则的判定函数：能读 `ClosureCtx` 的全部 state，因此跨字段校验天然成立。
pub type RuleCheck =
    Arc<dyn Fn(Option<&Value>, &ClosureCtx<'_>) -> Result<(), String> + Send + Sync>;

#[derive(Clone)]
pub(super) enum RuleKind {
    Required,
    RequiredIf {
        other: String,
        value: Value,
    },
    RequiredUnless {
        other: String,
        value: Value,
    },
    MinLength(usize),
    MaxLength(usize),
    Size(usize),
    MinValue(f64),
    MaxValue(f64),
    Between(f64, f64),
    MultipleOf(f64),
    Email,
    Url,
    HttpUrl,
    Domain,
    JsonObject,
    MinorMoneyRange(i64, i64),
    Pattern {
        pattern: String,
        description: String,
    },
    Alpha,
    AlphaNum,
    AlphaDash,
    Numeric,
    Integer,
    StartsWith(String),
    EndsWith(String),
    In(Vec<String>),
    NotIn(Vec<String>),
    Confirmed,
    Same(String),
    Different(String),
    Accepted,
    Declined,
    Custom {
        key: &'static str,
        check: RuleCheck,
    },
}

/// 一条校验规则。用关联函数构造，用 `message` 覆盖单条文案。
#[derive(Clone)]
pub struct Rule {
    pub(super) kind: RuleKind,
    message: Option<Closure<String>>,
}

impl Rule {
    pub(super) fn of(kind: RuleKind) -> Self {
        Self {
            kind,
            message: None,
        }
    }

    /// 覆盖本条规则的失败文案，优先级高于字段级 `validation_messages`。文案里的 `:attribute` 由字段在最终输出前替换。
    pub fn message(mut self, message: impl IntoClosure<String>) -> Self {
        self.message = Some(message.into_closure());
        self
    }

    /// 规则的稳定 key，字段级 `validation_messages` 按它覆盖文案。
    pub fn key(&self) -> &'static str {
        match &self.kind {
            RuleKind::Required => "required",
            RuleKind::RequiredIf { .. } => "required_if",
            RuleKind::RequiredUnless { .. } => "required_unless",
            RuleKind::MinLength(_) => "min_length",
            RuleKind::MaxLength(_) => "max_length",
            RuleKind::Size(_) => "size",
            RuleKind::MinValue(_) => "min_value",
            RuleKind::MaxValue(_) => "max_value",
            RuleKind::Between(_, _) => "between",
            RuleKind::MultipleOf(_) => "multiple_of",
            RuleKind::Email => "email",
            RuleKind::Url => "url",
            RuleKind::HttpUrl => "http_url",
            RuleKind::Domain => "domain",
            RuleKind::JsonObject => "json_object",
            RuleKind::MinorMoneyRange(_, _) => "minor_money_range",
            RuleKind::Pattern { .. } => "regex",
            RuleKind::Alpha => "alpha",
            RuleKind::AlphaNum => "alpha_num",
            RuleKind::AlphaDash => "alpha_dash",
            RuleKind::Numeric => "numeric",
            RuleKind::Integer => "integer",
            RuleKind::StartsWith(_) => "starts_with",
            RuleKind::EndsWith(_) => "ends_with",
            RuleKind::In(_) => "in",
            RuleKind::NotIn(_) => "not_in",
            RuleKind::Confirmed => "confirmed",
            RuleKind::Same(_) => "same",
            RuleKind::Different(_) => "different",
            RuleKind::Accepted => "accepted",
            RuleKind::Declined => "declined",
            RuleKind::Custom { key, .. } => key,
        }
    }

    /// 值为空时仍然判定的规则。其余规则对空值放行，空值由 required 家族负责，否则一个可选字段留空就会同时报出格式错误。
    pub fn applies_to_empty(&self) -> bool {
        matches!(
            self.kind,
            RuleKind::Required
                | RuleKind::RequiredIf { .. }
                | RuleKind::RequiredUnless { .. }
                | RuleKind::Accepted
                | RuleKind::Declined
                | RuleKind::Custom { .. }
        )
    }

    /// 本条规则此刻是否让字段成为必填，决定 HTML `required` 与 label 星号。
    pub fn requires_value(&self, ctx: &ClosureCtx<'_>) -> bool {
        match &self.kind {
            RuleKind::Required | RuleKind::Accepted => true,
            RuleKind::RequiredIf { other, value } => check::loose_eq(ctx.get(other), value),
            RuleKind::RequiredUnless { other, value } => !check::loose_eq(ctx.get(other), value),
            _ => false,
        }
    }

    pub(crate) fn override_message(&self, ctx: &ClosureCtx<'_>) -> Option<String> {
        self.message.as_ref().map(|message| message.get(ctx))
    }
}

/// 空值判定：缺席、Null、空串与空数组算空，`false` 与 `0` 不算空。
pub fn is_empty_value(value: Option<&Value>) -> bool {
    match value {
        None | Some(Value::Null) => true,
        Some(Value::String(text)) => text.trim().is_empty(),
        Some(Value::Array(items)) => items.is_empty(),
        Some(Value::Object(entries)) => entries.is_empty(),
        _ => false,
    }
}

/// 整数取值不写小数点，否则 `min_value(1.0)` 会渲染成 `min="1.0"` 而与作者写法脱节。
fn number_text(value: f64) -> String {
    if value.fract() == 0.0 && value.abs() < 1e15 {
        (value as i64).to_string()
    } else {
        value.to_string()
    }
}
