//! 规则的服务端判定。判定是纯函数：取值加上下文进去，`Ok(())` 或默认文案出来。
//! 文案里的 `:attribute` 由字段在最终输出前替换成 `validation_attribute` 或 label。

use super::pattern;
use super::{number_text, Rule, RuleKind, ALPHA_DASH_PATTERN, ALPHA_NUM_PATTERN, ALPHA_PATTERN};
use crate::schema::ClosureCtx;
use crate::value::{cell_text, truthy};
use serde_json::Value;

impl Rule {
    /// 判定本条规则。空值是否走到这里由 `applies_to_empty` 决定，本函数不再重复判空。
    pub fn check(&self, value: Option<&Value>, ctx: &ClosureCtx<'_>) -> Result<(), String> {
        let text = cell_text(value);
        match &self.kind {
            RuleKind::Required => empty_guard(value, super::REQUIRED_MESSAGE),
            RuleKind::RequiredIf { .. } | RuleKind::RequiredUnless { .. } => {
                self.required_family(value, ctx)
            }
            RuleKind::Accepted => ok_if(
                matches!(text.as_str(), "yes" | "on" | "1" | "true"),
                ":attribute 必须被接受。",
            ),
            RuleKind::Declined => ok_if(
                matches!(text.as_str(), "no" | "off" | "0" | "false"),
                ":attribute 必须被拒绝。",
            ),
            RuleKind::MinLength(min) => ok_if(
                length_of(value, &text) >= *min,
                &format!(":attribute 至少需要 {min} 个字符。"),
            ),
            RuleKind::MaxLength(max) => ok_if(
                length_of(value, &text) <= *max,
                &format!(":attribute 最多 {max} 个字符。"),
            ),
            RuleKind::Size(size) => self.check_size(value, &text, *size),
            RuleKind::MinValue(min) => ok_if(
                number_of(value, &text).is_some_and(|number| number >= *min),
                &format!(":attribute 不能小于 {}。", number_text(*min)),
            ),
            RuleKind::MaxValue(max) => ok_if(
                number_of(value, &text).is_some_and(|number| number <= *max),
                &format!(":attribute 不能大于 {}。", number_text(*max)),
            ),
            RuleKind::Between(min, max) => ok_if(
                number_of(value, &text).is_some_and(|number| number >= *min && number <= *max),
                &format!(
                    ":attribute 必须在 {} 与 {} 之间。",
                    number_text(*min),
                    number_text(*max)
                ),
            ),
            RuleKind::MultipleOf(step) => ok_if(
                is_multiple_of(number_of(value, &text), *step),
                &format!(":attribute 必须是 {} 的倍数。", number_text(*step)),
            ),
            RuleKind::Email => ok_if(is_email(&text), ":attribute 必须是有效的邮箱地址。"),
            RuleKind::Url => ok_if(is_url(&text), ":attribute 必须是有效的 URL。"),
            RuleKind::Pattern {
                pattern,
                description,
            } => ok_if(
                pattern::matches(pattern, &text),
                &format!(":attribute 格式不正确，需要{description}。"),
            ),
            RuleKind::Alpha => ok_if(
                pattern::matches(ALPHA_PATTERN, &text),
                ":attribute 只能包含字母。",
            ),
            RuleKind::AlphaNum => ok_if(
                pattern::matches(ALPHA_NUM_PATTERN, &text),
                ":attribute 只能包含字母和数字。",
            ),
            RuleKind::AlphaDash => ok_if(
                pattern::matches(ALPHA_DASH_PATTERN, &text),
                ":attribute 只能包含字母、数字、下划线和连字符。",
            ),
            RuleKind::Numeric => {
                ok_if(number_of(value, &text).is_some(), ":attribute 必须是数字。")
            }
            RuleKind::Integer => ok_if(is_integer(value, &text), ":attribute 必须是整数。"),
            RuleKind::StartsWith(prefix) => ok_if(
                text.starts_with(prefix.as_str()),
                &format!(":attribute 必须以 {prefix} 开头。"),
            ),
            RuleKind::EndsWith(suffix) => ok_if(
                text.ends_with(suffix.as_str()),
                &format!(":attribute 必须以 {suffix} 结尾。"),
            ),
            RuleKind::In(values) => ok_if(
                values.iter().any(|allowed| allowed == &text),
                ":attribute 不在允许的取值范围内。",
            ),
            RuleKind::NotIn(values) => ok_if(
                !values.iter().any(|denied| denied == &text),
                ":attribute 不能取该值。",
            ),
            RuleKind::Confirmed => {
                let other = format!("{}_confirmation", ctx.name());
                ok_if(
                    cell_text(ctx.get(&other)) == text,
                    ":attribute 两次输入不一致。",
                )
            }
            RuleKind::Same(other) => ok_if(
                cell_text(ctx.get(other)) == text,
                &format!(":attribute 必须与 {other} 相同。"),
            ),
            RuleKind::Different(other) => ok_if(
                cell_text(ctx.get(other)) != text,
                &format!(":attribute 不能与 {other} 相同。"),
            ),
            RuleKind::Custom { check, .. } => check(value, ctx),
        }
    }

    fn required_family(&self, value: Option<&Value>, ctx: &ClosureCtx<'_>) -> Result<(), String> {
        if !self.requires_value(ctx) {
            return Ok(());
        }
        let message = match &self.kind {
            RuleKind::RequiredIf {
                other,
                value: expected,
            } => format!(
                ":attribute 在 {other} 为 {} 时不能为空。",
                cell_text(Some(expected))
            ),
            RuleKind::RequiredUnless {
                other,
                value: expected,
            } => format!(
                ":attribute 在 {other} 不为 {} 时不能为空。",
                cell_text(Some(expected))
            ),
            _ => super::REQUIRED_MESSAGE.to_string(),
        };
        empty_guard(value, &message)
    }

    fn check_size(&self, value: Option<&Value>, text: &str, size: usize) -> Result<(), String> {
        if let Some(number) = numeric_value(value) {
            return ok_if(
                number == size as f64,
                &format!(":attribute 必须等于 {size}。"),
            );
        }
        ok_if(
            length_of(value, text) == size,
            &format!(":attribute 的长度必须是 {size}。"),
        )
    }
}

fn ok_if(passed: bool, message: &str) -> Result<(), String> {
    if passed {
        Ok(())
    } else {
        Err(message.to_string())
    }
}

fn empty_guard(value: Option<&Value>, message: &str) -> Result<(), String> {
    ok_if(!super::is_empty_value(value), message)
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
        Value::Bool(flag) => actual.is_some() && truthy(actual) == *flag,
        expected => cell_text(actual) == cell_text(Some(expected)),
    }
}
