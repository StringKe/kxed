//! garde 的错误只带一段文案。校验期间装上 [`RuleCodes`]，内置规则的文案改成「规则 code、参数、英文原文」的编码，
//! 校验结束再解回 [`FieldViolation`]；`#[garde(custom)]` 不经过 `I18n`，没有编码前缀的文案按 `custom` 规则原样保留。

use crate::handler::{FieldViolation, CUSTOM_RULE};
use garde::i18n::{
    DefaultI18n, I18n, InvalidCreditCard, InvalidEmail, InvalidPhoneNumber, InvalidUrl, IpKind,
};
use std::borrow::Cow;
use std::fmt::{Debug, Display};

const MARK: char = '\u{0}';
const RULES: &[&str] = &[
    "length_min",
    "length_max",
    "range_min",
    "range_max",
    "credit_card",
    "pattern",
    "contains",
    "url",
    "prefix",
    "suffix",
    "phone_number",
    "ip",
    "matches",
    "email",
    "ascii",
    "alphanumeric",
    "required",
];
const PARAMS: &[&str] = &["min", "max", "pattern", "reason", "kind", "other"];

pub(super) fn violations<T: garde::Validate>(
    value: &T,
    context: &T::Context,
) -> Result<(), Vec<FieldViolation>> {
    garde::with_i18n(RuleCodes, || value.validate_with(context)).map_err(|report| {
        report
            .iter()
            .map(|(path, error)| decode(path.to_string(), error.message()))
            .collect()
    })
}

pub(super) fn decode(field: String, message: &str) -> FieldViolation {
    match parse(message) {
        Some((rule, params, english)) => params.into_iter().fold(
            FieldViolation::new(field, rule, english),
            |violation, (key, value)| violation.with_param(key, value),
        ),
        None => FieldViolation::new(field, CUSTOM_RULE, message),
    }
}

type Parsed<'a> = (&'static str, Vec<(&'static str, String)>, &'a str);

fn parse(message: &str) -> Option<Parsed<'_>> {
    let (head, english) = message.strip_prefix(MARK)?.split_once("\u{0}\u{0}")?;
    let mut parts = head.split(MARK);
    let name = parts.next()?;
    let rule = *RULES.iter().find(|rule| **rule == name)?;
    let params = parts
        .map(|part| {
            let (key, value) = part.split_once('=')?;
            let key = *PARAMS.iter().find(|known| **known == key)?;
            Some((key, value.to_owned()))
        })
        .collect::<Option<Vec<_>>>()?;
    Some((rule, params, english))
}

fn encode(
    rule: &'static str,
    params: &[(&'static str, String)],
    english: Cow<'static, str>,
) -> Cow<'static, str> {
    debug_assert!(RULES.contains(&rule), "unregistered rule {rule}");
    let mut text = String::new();
    text.push(MARK);
    text.push_str(rule);
    for (key, value) in params {
        debug_assert!(PARAMS.contains(key), "unregistered param {key}");
        text.push(MARK);
        text.push_str(key);
        text.push('=');
        text.push_str(&value.replace(MARK, "\u{FFFD}"));
    }
    text.push(MARK);
    text.push(MARK);
    text.push_str(&english);
    text.into()
}

/// 枚举变体名转成 snake_case 作为 `reason` 参数的稳定取值，例如 `MissingAt` -> `missing_at`。
pub(super) fn variant(value: &impl Debug) -> String {
    let mut out = String::new();
    for (index, letter) in format!("{value:?}").chars().enumerate() {
        if letter.is_ascii_uppercase() {
            if index > 0 {
                out.push('_');
            }
            out.push(letter.to_ascii_lowercase());
        } else {
            out.push(letter);
        }
    }
    out
}

fn shown(value: &dyn Display) -> String {
    value.to_string()
}

struct RuleCodes;

impl I18n for RuleCodes {
    fn length_lower_than(&self, min: usize) -> Cow<'static, str> {
        let english = DefaultI18n.length_lower_than(min);
        encode("length_min", &[("min", min.to_string())], english)
    }

    fn length_greater_than(&self, max: usize) -> Cow<'static, str> {
        let english = DefaultI18n.length_greater_than(max);
        encode("length_max", &[("max", max.to_string())], english)
    }

    fn range_lower_than(&self, min: &dyn Display) -> Cow<'static, str> {
        let english = DefaultI18n.range_lower_than(min);
        encode("range_min", &[("min", shown(min))], english)
    }

    fn range_greater_than(&self, max: &dyn Display) -> Cow<'static, str> {
        let english = DefaultI18n.range_greater_than(max);
        encode("range_max", &[("max", shown(max))], english)
    }

    fn credit_card_invalid(&self, reason: InvalidCreditCard) -> Cow<'static, str> {
        let english = DefaultI18n.credit_card_invalid(reason);
        encode("credit_card", &[("reason", variant(&reason))], english)
    }

    fn pattern_no_match(&self, pattern: &dyn Display) -> Cow<'static, str> {
        let english = DefaultI18n.pattern_no_match(pattern);
        encode("pattern", &[("pattern", shown(pattern))], english)
    }

    fn contains_missing(&self, pattern: &dyn Display) -> Cow<'static, str> {
        let english = DefaultI18n.contains_missing(pattern);
        encode("contains", &[("pattern", shown(pattern))], english)
    }

    fn url_invalid(&self, reason: InvalidUrl) -> Cow<'static, str> {
        let english = DefaultI18n.url_invalid(reason);
        encode("url", &[("reason", variant(&reason))], english)
    }

    fn prefix_missing(&self, pattern: &dyn Display) -> Cow<'static, str> {
        let english = DefaultI18n.prefix_missing(pattern);
        encode("prefix", &[("pattern", shown(pattern))], english)
    }

    fn suffix_missing(&self, pattern: &dyn Display) -> Cow<'static, str> {
        let english = DefaultI18n.suffix_missing(pattern);
        encode("suffix", &[("pattern", shown(pattern))], english)
    }

    fn phone_number_invalid(&self, reason: InvalidPhoneNumber) -> Cow<'static, str> {
        let english = DefaultI18n.phone_number_invalid(reason);
        encode("phone_number", &[("reason", variant(&reason))], english)
    }

    fn ip_invalid(&self, kind: IpKind) -> Cow<'static, str> {
        let english = DefaultI18n.ip_invalid(kind);
        encode("ip", &[("kind", kind.to_string())], english)
    }

    fn matches_field_mismatch(&self, field: &dyn Display) -> Cow<'static, str> {
        let english = DefaultI18n.matches_field_mismatch(field);
        encode("matches", &[("other", shown(field))], english)
    }

    fn email_invalid(&self, reason: InvalidEmail) -> Cow<'static, str> {
        let english = DefaultI18n.email_invalid(reason);
        encode("email", &[("reason", variant(&reason))], english)
    }

    fn ascii_invalid(&self) -> Cow<'static, str> {
        encode("ascii", &[], DefaultI18n.ascii_invalid())
    }

    fn alphanumeric_invalid(&self) -> Cow<'static, str> {
        encode("alphanumeric", &[], DefaultI18n.alphanumeric_invalid())
    }

    fn required_not_set(&self) -> Cow<'static, str> {
        encode("required", &[], DefaultI18n.required_not_set())
    }
}
