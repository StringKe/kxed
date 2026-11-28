use crate::i18n::MESSAGES;
use kxed::plugins::livecell::sdui::{Rule, Schema, TextInput};

/// 页面表单的 `Rule` 与 procedure input 的 garde 规则取同一组上限，`i18n/*.ftl` 的说明写同一个数，`orders::tests` 核对两边一致。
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
