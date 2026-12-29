//! 规则的服务端判定。判定是纯函数：取值加上下文进去，`Ok(())` 或默认文案出来。文案里的 `:attribute` 由字段在最终输出前替换成 `validation_attribute` 或 label。

use super::pattern;
use super::{ALPHA_DASH_PATTERN, ALPHA_NUM_PATTERN, ALPHA_PATTERN, Rule, RuleKind};
use crate::sdui::MessageArg;
use crate::sdui::schema::ClosureCtx;
use crate::sdui::value::{cell_text, is_truthy};
use serde_json::Value;

impl Rule {
    /// 判定本条规则。空值是否走到这里由 `applies_to_empty` 决定，本函数不做这层过滤。
    pub fn check(&self, value: Option<&Value>, ctx: &ClosureCtx<'_>) -> Result<(), String> {
        let text = cell_text(value);
        match &self.kind {
            RuleKind::Custom { check, .. } => check(value, ctx),
            RuleKind::Size(size) => self.check_size(value, &text, *size, ctx),
            _ => ok_if(self.passes(value, &text, ctx), || self.default_message(ctx)),
        }
    }

    /// 除 `Size` 与 `Custom` 外的判定。条件必填在条件不成立时视为通过。
    fn passes(&self, value: Option<&Value>, text: &str, ctx: &ClosureCtx<'_>) -> bool {
        match &self.kind {
            RuleKind::Required => !super::is_empty_value(value),
            RuleKind::RequiredIf { .. } | RuleKind::RequiredUnless { .. } => {
                !self.requires_value(ctx) || !super::is_empty_value(value)
            }
            RuleKind::Accepted => matches!(text, "yes" | "on" | "1" | "true"),
            RuleKind::Declined => matches!(text, "no" | "off" | "0" | "false"),
            RuleKind::MinLength(min) => length_of(value, text) >= *min,
            RuleKind::MaxLength(max) => length_of(value, text) <= *max,
            RuleKind::MinValue(min) => number_of(value, text).is_some_and(|n| n >= *min),
            RuleKind::MaxValue(max) => number_of(value, text).is_some_and(|n| n <= *max),
            RuleKind::Between(min, max) => {
                number_of(value, text).is_some_and(|n| n >= *min && n <= *max)
            }
            RuleKind::MultipleOf(step) => is_multiple_of(number_of(value, text), *step),
            RuleKind::Email => is_email(text),
            RuleKind::Url => is_url(text),
            RuleKind::HttpUrl => is_http_url(text),
            RuleKind::Domain => is_domain(text),
            RuleKind::JsonObject => is_json_object(value, text),
            RuleKind::MinorMoneyRange(min, max) => is_minor_money_in_range(value, text, *min, *max),
            RuleKind::Pattern { pattern, .. } => pattern::matches(pattern, text),
            RuleKind::Alpha => pattern::matches(ALPHA_PATTERN, text),
            RuleKind::AlphaNum => pattern::matches(ALPHA_NUM_PATTERN, text),
            RuleKind::AlphaDash => pattern::matches(ALPHA_DASH_PATTERN, text),
            RuleKind::Numeric => number_of(value, text).is_some(),
            RuleKind::Integer => is_integer(value, text),
            RuleKind::StartsWith(prefix) => text.starts_with(prefix.as_str()),
            RuleKind::EndsWith(suffix) => text.ends_with(suffix.as_str()),
            RuleKind::In(values) => values.iter().any(|allowed| allowed == text),
            RuleKind::NotIn(values) => !values.iter().any(|denied| denied == text),
            RuleKind::Confirmed => {
                cell_text(ctx.get(&format!("{}_confirmation", ctx.name()))) == text
            }
            RuleKind::Same(other) => cell_text(ctx.get(other)) == text,
            RuleKind::Different(other) => cell_text(ctx.get(other)) != text,
            RuleKind::Size(_) | RuleKind::Custom { .. } => true,
        }
    }

    /// 判定失败时的默认文案，与取值无关。服务端判定与下发给浏览器的规则共用它，两侧文案因此逐字相同。`Size` 的文案取决于取值是数字还是文本，`Custom` 的文案由闭包给出，二者没有取值无关的文案。
    pub(crate) fn default_message(&self, ctx: &ClosureCtx<'_>) -> String {
        let number = MessageArg::Number;
        let (key, args): (&str, Vec<(&str, MessageArg)>) = match &self.kind {
            RuleKind::Required => (super::REQUIRED_MESSAGE, Vec::new()),
            RuleKind::RequiredIf { other, value } => (
                "sdui-rule-required-if",
                vec![
                    ("other", other.as_str().into()),
                    ("value", cell_text(Some(value)).into()),
                ],
            ),
            RuleKind::RequiredUnless { other, value } => (
                "sdui-rule-required-unless",
                vec![
                    ("other", other.as_str().into()),
                    ("value", cell_text(Some(value)).into()),
                ],
            ),
            RuleKind::Accepted => ("sdui-rule-accepted", Vec::new()),
            RuleKind::Declined => ("sdui-rule-declined", Vec::new()),
            RuleKind::MinLength(min) => {
                ("sdui-rule-min-length", vec![("min", number(*min as f64))])
            }
            RuleKind::MaxLength(max) => {
                ("sdui-rule-max-length", vec![("max", number(*max as f64))])
            }
            RuleKind::MinValue(min) => ("sdui-rule-min-value", vec![("min", number(*min))]),
            RuleKind::MaxValue(max) => ("sdui-rule-max-value", vec![("max", number(*max))]),
            RuleKind::Between(min, max) => (
                "sdui-rule-between",
                vec![("min", number(*min)), ("max", number(*max))],
            ),
            RuleKind::MultipleOf(step) => ("sdui-rule-multiple-of", vec![("step", number(*step))]),
            RuleKind::Email => ("sdui-rule-email", Vec::new()),
            RuleKind::Url => ("sdui-rule-url", Vec::new()),
            RuleKind::HttpUrl => {
                return localized_rule_message(
                    ctx,
                    "sdui-rule-http-url",
                    ":attribute必须是有效的 HTTP 或 HTTPS 网址",
                    ":attribute फ़ील्ड मान्य HTTP या HTTPS URL होनी चाहिए",
                    "The :attribute field must be a valid HTTP or HTTPS URL",
                );
            }
            RuleKind::Domain => {
                return localized_rule_message(
                    ctx,
                    "sdui-rule-domain",
                    ":attribute必须是有效的域名",
                    ":attribute फ़ील्ड मान्य डोमेन नाम होनी चाहिए",
                    "The :attribute field must be a valid domain name",
                );
            }
            RuleKind::JsonObject => {
                return localized_rule_message(
                    ctx,
                    "sdui-rule-json-object",
                    ":attribute必须是有效的 JSON 对象",
                    ":attribute फ़ील्ड मान्य JSON ऑब्जेक्ट होनी चाहिए",
                    "The :attribute field must be a valid JSON object",
                );
            }
            RuleKind::MinorMoneyRange(min, max) => {
                let zh = format!(":attribute必须是 {min} 到 {max} 之间的整数金额（最小单位）");
                let hi = format!(
                    ":attribute फ़ील्ड {min} और {max} के बीच एक पूर्णांक राशि (न्यूनतम इकाई) होनी चाहिए"
                );
                let en = format!(
                    "The :attribute field must be an integer amount (minor units) between {min} and {max}"
                );
                return localized_rule_message(ctx, "sdui-rule-minor-money-range", &zh, &hi, &en);
            }
            RuleKind::Pattern { description, .. } => (
                "sdui-rule-pattern",
                vec![("description", described(description, ctx).into())],
            ),
            RuleKind::Alpha => ("sdui-rule-alpha", Vec::new()),
            RuleKind::AlphaNum => ("sdui-rule-alpha-num", Vec::new()),
            RuleKind::AlphaDash => ("sdui-rule-alpha-dash", Vec::new()),
            RuleKind::Numeric => ("sdui-rule-numeric", Vec::new()),
            RuleKind::Integer => ("sdui-rule-integer", Vec::new()),
            RuleKind::StartsWith(prefix) => (
                "sdui-rule-starts-with",
                vec![("prefix", prefix.as_str().into())],
            ),
            RuleKind::EndsWith(suffix) => (
                "sdui-rule-ends-with",
                vec![("suffix", suffix.as_str().into())],
            ),
            RuleKind::In(_) | RuleKind::NotIn(_) => ("sdui-rule-in", Vec::new()),
            RuleKind::Confirmed => ("sdui-rule-confirmed", Vec::new()),
            RuleKind::Same(other) => ("sdui-rule-same", vec![("other", other.as_str().into())]),
            RuleKind::Different(other) => (
                "sdui-rule-different",
                vec![("other", other.as_str().into())],
            ),
            RuleKind::Size(_) | RuleKind::Custom { .. } => return String::new(),
        };
        ctx.sdui_with(key, &args)
    }

    fn check_size(
        &self,
        value: Option<&Value>,
        text: &str,
        size: usize,
        ctx: &ClosureCtx<'_>,
    ) -> Result<(), String> {
        let size_arg = [("size", MessageArg::Number(size as f64))];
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
    if crate::sdui::i18n::builtin().defines(description) {
        ctx.sdui(description)
    } else {
        description.to_string()
    }
}

fn ok_if(passed: bool, message: impl FnOnce() -> String) -> Result<(), String> {
    if passed { Ok(()) } else { Err(message()) }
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

fn is_http_url(text: &str) -> bool {
    let Some((scheme, rest)) = text.split_once("://") else {
        return false;
    };
    if !(scheme.eq_ignore_ascii_case("http") || scheme.eq_ignore_ascii_case("https")) {
        return false;
    }
    if rest.is_empty() || rest.contains(char::is_whitespace) {
        return false;
    }
    let authority = rest.split(['/', '?', '#']).next().unwrap_or_default();
    if authority.is_empty() {
        return false;
    }
    let host_port = authority
        .rsplit_once('@')
        .map_or(authority, |(_, host)| host);
    if host_port.is_empty() {
        return false;
    }
    if let Some(ipv6_rest) = host_port.strip_prefix('[') {
        let Some((addr, after_bracket)) = ipv6_rest.split_once(']') else {
            return false;
        };
        if addr.is_empty() {
            return false;
        }
        return match after_bracket {
            "" => true,
            port_part => port_part.strip_prefix(':').is_some_and(is_valid_port),
        };
    }
    match host_port.rsplit_once(':') {
        Some((host, port)) => !host.is_empty() && is_valid_port(port),
        None => true,
    }
}

fn is_valid_port(port: &str) -> bool {
    !port.is_empty()
        && port.bytes().all(|byte| byte.is_ascii_digit())
        && port.parse::<u16>().is_ok_and(|value| value > 0)
}

fn is_domain(text: &str) -> bool {
    if text.is_empty() || text.len() > 253 || !text.is_ascii() {
        return false;
    }
    if !text.contains('.') {
        return false;
    }
    let mut last_label = "";
    for label in text.split('.') {
        if label.is_empty() || label.len() > 63 {
            return false;
        }
        if label.starts_with('-') || label.ends_with('-') {
            return false;
        }
        if !label
            .bytes()
            .all(|byte| byte.is_ascii_alphanumeric() || byte == b'-')
        {
            return false;
        }
        last_label = label;
    }
    last_label.len() >= 2 && !last_label.bytes().all(|byte| byte.is_ascii_digit())
}

fn is_json_object(value: Option<&Value>, text: &str) -> bool {
    match value {
        Some(Value::Object(_)) => true,
        Some(Value::String(raw)) => {
            serde_json::from_str::<Value>(raw.trim()).is_ok_and(|parsed| parsed.is_object())
        }
        Some(_) => false,
        None => serde_json::from_str::<Value>(text.trim()).is_ok_and(|parsed| parsed.is_object()),
    }
}

fn is_minor_money_in_range(value: Option<&Value>, text: &str, min: i64, max: i64) -> bool {
    let parsed = match value {
        Some(Value::Number(number)) => number.as_i64(),
        Some(Value::String(raw)) => raw.trim().parse::<i64>().ok(),
        Some(_) => None,
        None => text.trim().parse::<i64>().ok(),
    };
    parsed.is_some_and(|amount| amount >= min && amount <= max)
}

fn localized_rule_message(ctx: &ClosureCtx<'_>, key: &str, zh: &str, hi: &str, en: &str) -> String {
    if crate::sdui::i18n::builtin().defines(key) {
        return ctx.sdui(key);
    }
    let tag = ctx.locale().to_string();
    let lower = tag.to_ascii_lowercase();
    if lower.starts_with("zh") {
        zh.to_owned()
    } else if lower.starts_with("hi") {
        hi.to_owned()
    } else {
        en.to_owned()
    }
}

/// 宽松相等：store 写回的永远是字符串，`"1"` 必须能与 JSON 里的 `1` 或 `true` 对上。
pub(crate) fn loose_eq(actual: Option<&Value>, expected: &Value) -> bool {
    match expected {
        expected if actual == Some(expected) => true,
        Value::Bool(flag) => actual.is_some() && is_truthy(actual) == *flag,
        expected => cell_text(actual) == cell_text(Some(expected)),
    }
}
