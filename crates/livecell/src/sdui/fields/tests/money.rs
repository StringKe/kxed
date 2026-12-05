//! MoneyInput 定点数金额控件与字段级 `hint_action(...)` 的单元测试。

use crate::sdui::actions::Action;
use crate::sdui::fields::{MoneyInput, Select, SelectOption, TextInput, Textarea};
use crate::sdui::schema::Validator;
use serde_json::json;

fn money_errors(field: &MoneyInput, value: serde_json::Value) -> Vec<String> {
    Validator::new()
        .field(field)
        .run(&json!({"amount": value}))
        .remove("amount")
        .unwrap_or_default()
}

#[test]
fn money_input_renders_decimal_inputmode_tabular_nums_right_align_and_currency() {
    let html = MoneyInput::make("amount")
        .label("结算金额")
        .currency("¥")
        .scale(2)
        .min("0.00")
        .max("999999.99")
        .value("128.5")
        .render()
        .into_string();

    assert!(html.contains("type=\"text\""), "{html}");
    assert!(html.contains("inputmode=\"decimal\""), "{html}");
    assert!(html.contains("font-variant-numeric:tabular-nums"), "{html}");
    assert!(html.contains("text-align:right"), "{html}");
    assert!(html.contains("data-kxed-tabular-nums=\"true\""), "{html}");
    assert!(html.contains("data-kxed-money-scale=\"2\""), "{html}");
    assert!(html.contains("data-kxed-money-currency"), "{html}");
    assert!(html.contains(">¥<"), "{html}");
    assert!(html.contains("value=\"128.50\""), "{html}");
    assert!(html.contains("data-min=\"0.00\""), "{html}");
    assert!(html.contains("data-max=\"999999.99\""), "{html}");
}

#[test]
fn money_input_validates_fixed_point_scale_and_bounds_without_float_loss() {
    let field = MoneyInput::make("amount")
        .scale(2)
        .min("0.00")
        .max("9007199254740993.99");

    assert!(money_errors(&field, json!("")).is_empty());
    assert!(money_errors(&field, json!("0.00")).is_empty());
    assert!(money_errors(&field, json!("-0.00")).is_empty());
    assert!(money_errors(&field, json!("9007199254740993.99")).is_empty());
    assert!(!money_errors(&field, json!("9007199254740994.00")).is_empty());
    assert!(!money_errors(&field, json!("-0.01")).is_empty());
    assert!(!money_errors(&field, json!("12.345")).is_empty());
    assert!(!money_errors(&field, json!("1e5")).is_empty());
    assert!(!money_errors(&field, json!("12.")).is_empty());
    assert!(!money_errors(&field, json!("abc")).is_empty());

    let integer_money = MoneyInput::make("amount").scale(0).min("-10").max("100");
    assert!(money_errors(&integer_money, json!("-10")).is_empty());
    assert!(money_errors(&integer_money, json!("100")).is_empty());
    assert!(!money_errors(&integer_money, json!("10.5")).is_empty());
    assert!(!money_errors(&integer_money, json!("-11")).is_empty());
}

#[test]
fn money_input_converts_fixed_point_strings_to_minor_units_losslessly() {
    assert_eq!(MoneyInput::parse_minor_units("12.34", 2), Some(1234));
    assert_eq!(MoneyInput::parse_minor_units("10", 2), Some(1000));
    assert_eq!(MoneyInput::parse_minor_units("-0.05", 2), Some(-5));
    assert_eq!(MoneyInput::parse_minor_units("-0.00", 2), Some(0));
    assert_eq!(MoneyInput::parse_minor_units("1.234", 2), None);
    assert_eq!(MoneyInput::parse_minor_units("1.234", 4), Some(12340));
    assert_eq!(MoneyInput::parse_minor_units("not-a-number", 2), None);
}

#[test]
fn hint_action_mounts_server_actions_in_label_slot_across_common_fields() {
    let translate = Action::make("translateTitle").label("一键翻译");
    let text_html = TextInput::make("title")
        .label("标题")
        .hint_action(translate)
        .render()
        .into_string();
    assert!(text_html.contains("kxed-slot-after-label"), "{text_html}");
    assert!(text_html.contains("kxed-field-hint-action"), "{text_html}");
    assert!(text_html.contains("data-kxed-hint-action"), "{text_html}");
    assert!(
        text_html.contains("data-livecell-click=\"translateTitle\""),
        "{text_html}"
    );
    assert!(text_html.contains("一键翻译"), "{text_html}");

    let textarea_html = Textarea::make("summary")
        .label("摘要")
        .hint_action(Action::make("aiSummarize").label("智能润色"))
        .render()
        .into_string();
    assert!(
        textarea_html.contains("data-livecell-click=\"aiSummarize\""),
        "{textarea_html}"
    );

    let select_html = Select::make("currency")
        .label("币种")
        .options([SelectOption::new("CNY", "人民币")])
        .hint_action(Action::make("syncRates").label("刷新汇率"))
        .render()
        .into_string();
    assert!(
        select_html.contains("data-livecell-click=\"syncRates\""),
        "{select_html}"
    );

    let money_html = MoneyInput::make("price")
        .label("单价")
        .currency("¥")
        .hint_actions([
            Action::make("genRandom").label("生成随机值"),
            Action::make("hiddenAction").label("隐藏").visible(false),
        ])
        .render()
        .into_string();
    assert!(
        money_html.contains("data-livecell-click=\"genRandom\""),
        "{money_html}"
    );
    assert!(!money_html.contains("hiddenAction"), "{money_html}");
}
