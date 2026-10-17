use super::store::Draft;
use crate::i18n::MESSAGES;
use kxed::plugins::livecell::fly::{ResourceError, ResourceErrorKind};
use kxed::plugins::livecell::sdui::{cell_text, Rule, Schema, TextInput, Validator};
use kxed::serde_json::Value;

/// 上限只在字段的 `Rule` 里生效，`i18n/*.ftl` 的说明与失败文案写同一个数，`orders::tests` 核对两边一致。
pub const MAX_TITLE_CHARS: usize = 120;
pub const MAX_REFERENCE_CHARS: usize = 40;
pub const MAX_AMOUNT: i64 = 1_000_000;

pub fn reference_field() -> TextInput {
    TextInput::make("reference")
        .label(MESSAGES.label("order-reference"))
        .helper_text(MESSAGES.label("order-reference-hint"))
        .rule(Rule::required())
        .rule(Rule::alpha_dash())
        .rule(Rule::max_length(MAX_REFERENCE_CHARS))
        .trim()
}

pub fn title_field() -> TextInput {
    TextInput::make("title")
        .label(MESSAGES.label("order-title"))
        .helper_text(MESSAGES.label("order-title-hint"))
        .rule(Rule::required())
        .rule(Rule::max_length(MAX_TITLE_CHARS))
        .trim()
        .live()
}

pub fn amount_field() -> TextInput {
    TextInput::make("amount")
        .label(MESSAGES.label("order-amount"))
        .helper_text(MESSAGES.label("order-amount-hint"))
        .rule(Rule::required())
        .rule(Rule::integer())
        .rule(Rule::between(0.0, MAX_AMOUNT as f64))
}

pub fn schema() -> Schema {
    Schema::new()
        .component(reference_field())
        .component(title_field())
        .component(amount_field())
}

/// 按字段声明顺序退回第一个不合格的字段，文案是示例目录里写明上限的那一条。
const FAILURES: [(&str, &str); 3] = [
    ("reference", "order-reference-invalid"),
    ("title", "order-title-invalid"),
    ("amount", "order-amount-invalid"),
];

fn amount_of(data: &Value) -> Option<i64> {
    match data.get("amount")? {
        Value::Number(number) => number.as_i64(),
        Value::String(text) => text.trim().parse().ok(),
        _ => None,
    }
}

fn invalid(field: &str, key: &'static str) -> ResourceError {
    ResourceError::translated(ResourceErrorKind::Invalid, MESSAGES.message(key)).on_field(field)
}

/// 写入前在服务端跑一遍表单字段上的同一组 `Rule`，不合格的字段带着名字退回表单；规则只写在字段上。
pub fn draft(data: &Value) -> Result<Draft, ResourceError> {
    let errors = Validator::from_schema(schema()).run(data);
    if let Some((field, key)) = FAILURES
        .into_iter()
        .find(|(field, _)| errors.contains_key(*field))
    {
        return Err(invalid(field, key));
    }
    let amount = amount_of(data).ok_or_else(|| invalid("amount", "order-amount-invalid"))?;
    Ok(Draft {
        reference: cell_text(data.get("reference")).trim().to_owned(),
        title: cell_text(data.get("title")).trim().to_owned(),
        amount,
    })
}
