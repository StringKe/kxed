//! 规则的服务端判定。判定是纯函数：取值加上下文进去，`Ok(())` 或默认文案出来。
//! 文案里的 `:attribute` 由字段在最终输出前替换成 `validation_attribute` 或 label。

use super::pattern;
use super::{number_text, Rule, RuleKind, ALPHA_DASH_PATTERN, ALPHA_NUM_PATTERN, ALPHA_PATTERN};
use crate::schema::ClosureCtx;
use crate::value::{cell_text, is_truthy};
use crate::MessageArg;
use serde_json::Value;

impl Rule {
    /// 判定本条规则。空值是否走到这里由 `applies_to_empty` 决定，本函数不再重复判空。
    pub fn check(&self, value: Option<&Value>, ctx: &ClosureCtx<'_>) -> Result<(), String> {
        let text = cell_text(value);
        let rule = |passed: bool, key: &str, args: &[(&str, MessageArg)]| {
            ok_if(passed, || ctx.sdui_with(key, args))
        };
        let number = |value: f64| MessageArg::Text(number_text(value));
        match &self.kind {
            RuleKind::Required => rule(!super::is_empty_value(value), super::REQUIRED_MESSAGE, &[]),
            RuleKind::RequiredIf { .. } | RuleKind::RequiredUnless { .. } => {
                self.required_family(value, ctx)
            }
            RuleKind::Accepted => rule(
                matches!(text.as_str(), "yes" | "on" | "1" | "true"),
                "sdui-rule-accepted",
                &[],
            ),
            RuleKind::Declined => rule(
                matches!(text.as_str(), "no" | "off" | "0" | "false"),
                "sdui-rule-declined",
                &[],
            ),
            RuleKind::MinLength(min) => rule(
                length_of(value, &text) >= *min,
                "sdui-rule-min-length",
                &[("min", number(*min as f64))],
            ),
            RuleKind::MaxLength(max) => rule(
                length_of(value, &text) <= *max,
                "sdui-rule-max-length",
                &[("max", number(*max as f64))],
            ),
            RuleKind::Size(size) => self.check_size(value, &text, *size, ctx),
            RuleKind::MinValue(min) => rule(
                number_of(value, &text).is_some_and(|n| n >= *min),
                "sdui-rule-min-value",
                &[("min", number(*min))],
            ),
            RuleKind::MaxValue(max) => rule(
                number_of(value, &text).is_some_and(|n| n <= *max),
                "sdui-rule-max-value",
                &[("max", number(*max))],
            ),
            RuleKind::Between(min, max) => rule(
                number_of(value, &text).is_some_and(|n| n >= *min && n <= *max),
                "sdui-rule-between",
                &[("min", number(*min)), ("max", number(*max))],
            ),
            RuleKind::MultipleOf(step) => rule(
                is_multiple_of(number_of(value, &text), *step),
                "sdui-rule-multiple-of",
                &[("step", number(*step))],
            ),
            RuleKind::Email => rule(is_email(&text), "sdui-rule-email", &[]),
            RuleKind::Url => rule(is_url(&text), "sdui-rule-url", &[]),
            RuleKind::Pattern {
                pattern,
                description,
            } => rule(
                pattern::matches(pattern, &text),
                "sdui-rule-pattern",
                &[("description", described(description, ctx).into())],
            ),
            RuleKind::Alpha => rule(
                pattern::matches(ALPHA_PATTERN, &text),
                "sdui-rule-alpha",
                &[],
            ),
            RuleKind::AlphaNum => rule(
                pattern::matches(ALPHA_NUM_PATTERN, &text),
                "sdui-rule-alpha-num",
                &[],
            ),
            RuleKind::AlphaDash => rule(
                pattern::matches(ALPHA_DASH_PATTERN, &text),
                "sdui-rule-alpha-dash",
                &[],
            ),
            RuleKind::Numeric => rule(number_of(value, &text).is_some(), "sdui-rule-numeric", &[]),
            RuleKind::Integer => rule(is_integer(value, &text), "sdui-rule-integer", &[]),
            RuleKind::StartsWith(prefix) => rule(
                text.starts_with(prefix.as_str()),
                "sdui-rule-starts-with",
                &[("prefix", prefix.as_str().into())],
            ),
            RuleKind::EndsWith(suffix) => rule(
                text.ends_with(suffix.as_str()),
                "sdui-rule-ends-with",
                &[("suffix", suffix.as_str().into())],
            ),
            RuleKind::In(values) => rule(
                values.iter().any(|allowed| allowed == &text),
                "sdui-rule-in",
                &[],
            ),
            RuleKind::NotIn(values) => rule(
                !values.iter().any(|denied| denied == &text),
                "sdui-rule-in",
                &[],
            ),
            RuleKind::Confirmed => {
                let other = format!("{}_confirmation", ctx.name());
                rule(
                    cell_text(ctx.get(&other)) == text,
                    "sdui-rule-confirmed",
                    &[],
                )
            }
            RuleKind::Same(other) => rule(
                cell_text(ctx.get(other)) == text,
                "sdui-rule-same",
                &[("other", other.as_str().into())],
            ),
            RuleKind::Different(other) => rule(
                cell_text(ctx.get(other)) != text,
                "sdui-rule-different",
                &[("other", other.as_str().into())],
            ),
            RuleKind::Custom { check, .. } => check(value, ctx),
        }
    }

    fn required_family(&self, value: Option<&Value>, ctx: &ClosureCtx<'_>) -> Result<(), String> {
        if !self.requires_value(ctx) {
            return Ok(());
        }
        let (key, other, expected) = match &self.kind {
            RuleKind::RequiredIf { other, value } => (
                "sdui-rule-required-if",
                other.as_str(),
                cell_text(Some(value)),
            ),
            RuleKind::RequiredUnless { other, value } => (
                "sdui-rule-required-unless",
                other.as_str(),
                cell_text(Some(value)),
            ),
            _ => (super::REQUIRED_MESSAGE, "", String::new()),
        };
        ok_if(!super::is_empty_value(value), || {
            ctx.sdui_with(key, &[("other", other.into()), ("value", expected.into())])
        })
    }

    fn check_size(
        &self,
        value: Option<&Value>,
        text: &str,
        size: usize,
        ctx: &ClosureCtx<'_>,
    ) -> Result<(), String> {
        let size_arg = [("size", MessageArg::Text(size.to_string()))];
        if let Some(number) = numeric_value(value) {
            return ok_if(number == size as f64, || {
                ctx.sdui_with("sdui-rule-size-value", &size_arg)
            });
        }
        ok_if(length_of(value, text) == size, || {
            ctx.sdui_with("sdui-rule-size-length", &size_arg)
        })
    }
}

/// 内置组件的格式说明写成目录 key，应用自己给的说明原样使用。
fn described(description: &str, ctx: &ClosureCtx<'_>) -> String {
    if crate::i18n::builtin().defines(description) {
        ctx.sdui(description)
    } else {
        description.to_string()
    }
}

fn ok_if(passed: bool, message: impl FnOnce() -> String) -> Result<(), String> {
    if passed {
        Ok(())
    } else {
        Err(message())
    }
}

fn length_of(value: Option<&Value>, text: &str) -> usize {
    match value {
        Some(Value::Array(items)) => items.len(),
        Some(Value::Object(entries)) => entries.len(),
        _ => text.chars().count(),
    }
}

fn numeric_value(value: Option<&Value>) -> Option<f64> {
    match value {
        Some(Value::Number(number)) => number.as_f64(),
        _ => None,
    }
}

fn number_of(value: Option<&Value>, text: &str) -> Option<f64> {
    // f64 的 FromStr 接受 NaN、inf 与 infinity，它们不是业务意义上的数字。
    numeric_value(value)
        .or_else(|| text.trim().parse::<f64>().ok())
        .filter(|number| number.is_finite())
}

fn is_integer(value: Option<&Value>, text: &str) -> bool {
    match numeric_value(value) {
        Some(number) => number.fract() == 0.0,
        None => text.trim().parse::<i64>().is_ok(),
    }
}

fn is_multiple_of(value: Option<f64>, step: f64) -> bool {
    let (Some(value), true) = (value, step != 0.0) else {
        return false;
    };
    let ratio = value / step;
    (ratio - ratio.round()).abs() < 1e-9
}

fn is_email(text: &str) -> bool {
    let Some((local, domain)) = text.split_once('@') else {
        return false;
    };
    let shaped =
        |part: &str| !part.is_empty() && !part.contains(char::is_whitespace) && !part.contains('@');
    shaped(local)
        && shaped(domain)
        && domain.contains('.')
        && domain
            .split('.')
            .all(|label| !label.is_empty() && !label.starts_with('-') && !label.ends_with('-'))
}

fn is_url(text: &str) -> bool {
    let Some((scheme, rest)) = text.split_once("://") else {
        return false;
    };
    let scheme_shaped = !scheme.is_empty()
        && scheme.starts_with(|first: char| first.is_ascii_alphabetic())
        && scheme.chars().all(|character| {
            character.is_ascii_alphanumeric() || matches!(character, '+' | '-' | '.')
        });
    let host = rest.split(['/', '?', '#']).next().unwrap_or_default();
    scheme_shaped && !host.is_empty() && !rest.contains(char::is_whitespace)
}

/// 宽松相等：store 写回的永远是字符串，`"1"` 必须能与 JSON 里的 `1` 或 `true` 对上。
pub(super) fn loose_eq(actual: Option<&Value>, expected: &Value) -> bool {
    match expected {
        expected if actual == Some(expected) => true,
        Value::Bool(flag) => actual.is_some() && is_truthy(actual) == *flag,
        expected => cell_text(actual) == cell_text(Some(expected)),
    }
}
