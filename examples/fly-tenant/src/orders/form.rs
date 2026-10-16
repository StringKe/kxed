use super::store::Draft;
use crate::i18n::{label, message};
use kxed::plugins::livecell::fly::{ResourceError, ResourceErrorKind};
use kxed::plugins::livecell::sdui::{cell_text, Rule, TextInput};
use kxed::serde_json::Value;

/// 上限同时写在 `i18n/*.ftl` 的说明与失败文案里，`orders::tests` 核对两边一致。
pub const MAX_TITLE_CHARS: usize = 120;
pub const MAX_REFERENCE_CHARS: usize = 40;
pub const MAX_AMOUNT: i64 = 1_000_000;

pub fn reference_field() -> TextInput {
    TextInput::make("reference")
        .label(label("order-reference"))
        .helper_text(label("order-reference-hint"))
        .rule(Rule::required())
        .rule(Rule::alpha_dash())
        .rule(Rule::max_length(MAX_REFERENCE_CHARS))
        .trim()
}

pub fn title_field() -> TextInput {
    TextInput::make("title")
        .label(label("order-title"))
        .helper_text(label("order-title-hint"))
        .rule(Rule::required())
        .rule(Rule::max_length(MAX_TITLE_CHARS))
        .trim()
        .live()
}

pub fn amount_field() -> TextInput {
    TextInput::make("amount")
        .label(label("order-amount"))
        .helper_text(label("order-amount-hint"))
        .rule(Rule::required())
        .rule(Rule::integer())
        .rule(Rule::between(0.0, MAX_AMOUNT as f64))
}

fn amount_of(data: &Value) -> Option<i64> {
    match data.get("amount")? {
        Value::Number(number) => number.as_i64(),
        Value::String(text) => text.trim().parse().ok(),
        _ => None,
    }
}

fn valid_reference(reference: &str) -> bool {
    !reference.is_empty()
        && reference.len() <= MAX_REFERENCE_CHARS
        && reference
            .bytes()
            .all(|byte| byte.is_ascii_alphanumeric() || byte == b'-' || byte == b'_')
}

fn invalid(key: &'static str, field: &str) -> ResourceError {
    ResourceError::translated(ResourceErrorKind::Invalid, message(key)).on_field(field)
}

/// 表单校验之外服务端再校验一次：写入只认这里放行的值，不合格的字段带着名字退回表单。
pub fn draft(data: &Value) -> Result<Draft, ResourceError> {
    let reference = cell_text(data.get("reference")).trim().to_owned();
    if !valid_reference(&reference) {
        return Err(invalid("order-reference-invalid", "reference"));
    }
    let title = cell_text(data.get("title")).trim().to_owned();
    if title.is_empty() || title.chars().count() > MAX_TITLE_CHARS {
        return Err(invalid("order-title-invalid", "title"));
    }
    let Some(amount) = amount_of(data).filter(|amount| (0..=MAX_AMOUNT).contains(amount)) else {
        return Err(invalid("order-amount-invalid", "amount"));
    };
    Ok(Draft {
        reference,
        title,
        amount,
    })
}
