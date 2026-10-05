use super::store::Draft;
use kxed::plugins::livecell::fly::ResourceError;
use kxed::plugins::livecell::sdui::{cell_text, Rule, TextInput};
use kxed::serde_json::Value;

const MAX_TITLE_CHARS: usize = 120;
const MAX_REFERENCE_CHARS: usize = 40;
const MAX_AMOUNT: i64 = 1_000_000;

pub fn reference_field() -> TextInput {
    TextInput::make("reference")
        .label("Reference")
        .rule(Rule::required())
        .rule(Rule::alpha_dash())
        .rule(Rule::max_length(MAX_REFERENCE_CHARS))
        .trim()
}

pub fn title_field() -> TextInput {
    TextInput::make("title")
        .label("Title")
        .rule(Rule::required())
        .rule(Rule::max_length(MAX_TITLE_CHARS))
        .trim()
        .live()
}

pub fn amount_field() -> TextInput {
    TextInput::make("amount")
        .label("Amount")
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

/// 表单校验之外服务端再校验一次：写入只认这里放行的值，不合格的字段带着名字退回表单。
pub fn draft(data: &Value) -> Result<Draft, ResourceError> {
    let reference = cell_text(data.get("reference")).trim().to_owned();
    if !valid_reference(&reference) {
        return Err(
            ResourceError::invalid("Use up to 40 letters, digits, dashes or underscores")
                .on_field("reference"),
        );
    }
    let title = cell_text(data.get("title")).trim().to_owned();
    if title.is_empty() || title.chars().count() > MAX_TITLE_CHARS {
        return Err(
            ResourceError::invalid("Enter a title of up to 120 characters").on_field("title"),
        );
    }
    let Some(amount) = amount_of(data).filter(|amount| (0..=MAX_AMOUNT).contains(amount)) else {
        return Err(
            ResourceError::invalid("Enter a whole amount from 0 to 1000000").on_field("amount"),
        );
    };
    Ok(Draft {
        reference,
        title,
        amount,
    })
}
