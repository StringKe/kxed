//! MoneyInput 定点数金额控件与字段级 `hint_action(...)` 的单元测试。

use crate::sdui::actions::Action;
use crate::sdui::fields::{MoneyInput, Select, SelectOption, TextInput, Textarea};
use crate::sdui::schema::{ClosureCtx, Dehydrator, Validator};
use kxed_utils::money::{Currency, Money};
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
        .currency(Currency::from_static("CNY"))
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
        .major_units()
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
        .currency(Currency::from_static("CNY"))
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

#[test]
fn money_input_currency_prefix_suffix_and_scale() {
    let usd = MoneyInput::make("amount")
        .currency(Currency::from_static("USD"))
        .value("12.5")
        .render()
        .into_string();
    let prefix_pos = usd.find("data-kxed-money-currency").unwrap();
    let input_pos = usd.find("<input").unwrap();
    assert!(prefix_pos < input_pos, "USD 符号应在前缀: {usd}");
    assert!(usd.contains(">$<"), "{usd}");
    assert!(usd.contains("data-kxed-money-scale=\"2\""), "{usd}");
    assert!(usd.contains("value=\"12.50\""), "{usd}");

    let usdt = MoneyInput::make("amount")
        .currency(Currency::from_static("USDT"))
        .value("99.5")
        .render()
        .into_string();
    let suffix_pos = usdt.find("data-kxed-money-currency").unwrap();
    let usdt_input_pos = usdt.find("<input").unwrap();
    assert!(suffix_pos > usdt_input_pos, "USDT 符号应在后缀: {usdt}");
    assert!(usdt.contains(">USDT<"), "{usdt}");

    let jpy = MoneyInput::make("amount").currency(Currency::from_static("JPY"));
    assert!(money_errors(&jpy, json!("1500")).is_empty());
    assert!(!money_errors(&jpy, json!("1500.5")).is_empty());

    // 3 位小数币种（KWD）支持渲染补零、3 位校验与最小货币单位往返
    let kwd = MoneyInput::make("amount")
        .currency(Currency::from_static("KWD"))
        .min("0.000")
        .max("500.000");
    let kwd_html = kwd.value("12.3").render().into_string();
    assert!(kwd_html.contains(">KWD<"), "{kwd_html}");
    assert!(
        kwd_html.contains("data-kxed-money-scale=\"3\""),
        "{kwd_html}"
    );
    assert!(kwd_html.contains("value=\"12.300\""), "{kwd_html}");

    let kwd_field = MoneyInput::make("amount").currency(Currency::from_static("KWD"));
    assert!(money_errors(&kwd_field, json!("12.345")).is_empty());
    assert!(!money_errors(&kwd_field, json!("12.3456")).is_empty());
    let base = ClosureCtx::empty();
    let kwd_hydrated = kwd_field
        .render_with_context(&base.for_record(&json!({"amount": 12345})))
        .into_string();
    assert!(kwd_hydrated.contains("value=\"12.345\""), "{kwd_hydrated}");
    let kwd_submitted = Dehydrator::new()
        .field(&kwd_field)
        .apply(&json!({"amount": "12.345"}));
    assert_eq!(kwd_submitted["amount"], json!(12345));

    // 自定义币种与 PKR 前缀展示
    let pkr_html = MoneyInput::make("amount")
        .currency(Currency::from_static("PKR"))
        .value("100")
        .render()
        .into_string();
    assert!(pkr_html.contains(">PKR<"), "{pkr_html}");
    assert!(pkr_html.contains("value=\"100.00\""), "{pkr_html}");
}

#[test]
fn money_input_minor_units_round_trip_without_double_scaling() {
    let field = MoneyInput::make("amount")
        .currency(Currency::from_static("USD"))
        .min("0.00")
        .max("5000.00");

    // 后端传入整数分 1234 -> 回显为主单位 "12.34"
    let base = ClosureCtx::empty();
    let minor_state = json!({"amount": 1234});
    let hydrated_html = field
        .render_with_context(&base.for_record(&minor_state))
        .into_string();
    assert!(hydrated_html.contains("value=\"12.34\""), "{hydrated_html}");
    assert!(
        hydrated_html.contains("data-kxed-money-minor-units=\"true\""),
        "{hydrated_html}"
    );

    // 用户输入或校验失败重渲染时 store 为 String("12.34") -> 不二次除以 100
    let edited_state = json!({"amount": "12.34"});
    let rerender_html = field
        .render_with_context(&base.for_record(&edited_state))
        .into_string();
    assert!(rerender_html.contains("value=\"12.34\""), "{rerender_html}");

    // 非法输入重渲染原样保留供用户修正
    let invalid_state = json!({"amount": "12.345"});
    assert!(!money_errors(&field, json!("12.345")).is_empty());
    let invalid_html = field
        .render_with_context(&base.for_record(&invalid_state))
        .into_string();
    assert!(invalid_html.contains("value=\"12.345\""), "{invalid_html}");

    // dehydrate 将主单位字符串无损转换为整数分 i64
    let submitted = Dehydrator::new()
        .field(&field)
        .apply(&json!({"amount": "123.45"}));
    assert_eq!(submitted["amount"], json!(12345));

    // 已是整数分直接透传，不重复乘 100
    let passthrough = Dehydrator::new()
        .field(&field)
        .apply(&json!({"amount": 12345}));
    assert_eq!(passthrough["amount"], json!(12345));

    // initial_money 直接同步币种与主单位回显
    let init_html = MoneyInput::make("price")
        .initial_money(Money::from_minor(98765, Currency::from_static("BRL")))
        .render()
        .into_string();
    assert!(init_html.contains(">R$<"), "{init_html}");
    assert!(init_html.contains("value=\"987.65\""), "{init_html}");
}
