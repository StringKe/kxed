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

#[test]
fn money_input_currency_field_hydrates_validates_and_dehydrates_dynamically() {
    let field = MoneyInput::make("amount")
        .currency_field("currency")
        .min("0")
        .max("100000");
    let base = ClosureCtx::empty();
    let validator = Validator::new().field(&field);
    let dehydrator = Dehydrator::new().field(&field);

    // 1. JPY（0 位小数，¥ 前缀）：整数 1500 直接回显为 "1500"，拒绝小数位，提交保持 1500
    let jpy_record = json!({"currency": "JPY", "amount": 1500});
    let jpy_html = field
        .render_with_context(&base.for_record(&jpy_record))
        .into_string();
    assert!(
        jpy_html.contains("data-kxed-money-scale=\"0\""),
        "{jpy_html}"
    );
    assert!(jpy_html.contains(">¥<"), "{jpy_html}");
    assert!(
        jpy_html.find("data-kxed-money-currency").unwrap() < jpy_html.find("<input").unwrap(),
        "JPY 符号应在前缀: {jpy_html}"
    );
    assert!(jpy_html.contains("value=\"1500\""), "{jpy_html}");
    // 重渲染字符串不二次缩放
    let jpy_rerender = field
        .render_with_context(&base.for_record(&json!({"currency": "JPY", "amount": "1500"})))
        .into_string();
    assert!(jpy_rerender.contains("value=\"1500\""), "{jpy_rerender}");
    assert!(validator
        .run(&json!({"currency": "JPY", "amount": "1500"}))
        .is_empty());
    assert!(validator
        .run(&json!({"currency": "JPY", "amount": "1500.5"}))
        .contains_key("amount"));
    assert_eq!(
        dehydrator.apply(&json!({"currency": "JPY", "amount": "1500"}))["amount"],
        json!(1500)
    );
    assert_eq!(
        dehydrator.apply(&json!({"currency": "JPY", "amount": 1500}))["amount"],
        json!(1500)
    );

    // 2. USD（2 位小数，$ 前缀）：同一表单字段切换到 USD 记录
    let usd_html = field
        .render_with_context(&base.for_record(&json!({"currency": "usd", "amount": 1234})))
        .into_string();
    assert!(
        usd_html.contains("data-kxed-money-scale=\"2\""),
        "{usd_html}"
    );
    assert!(usd_html.contains(">$<"), "{usd_html}");
    assert!(usd_html.contains("value=\"12.34\""), "{usd_html}");
    assert!(validator
        .run(&json!({"currency": "USD", "amount": "12.34"}))
        .is_empty());
    assert!(validator
        .run(&json!({"currency": "USD", "amount": "12.345"}))
        .contains_key("amount"));
    assert_eq!(
        dehydrator.apply(&json!({"currency": "USD", "amount": "12.34"}))["amount"],
        json!(1234)
    );

    // 3. KWD（3 位小数，KWD 前缀）：同一表单字段切换到 KWD 记录
    let kwd_html = field
        .render_with_context(&base.for_record(&json!({"currency": "KWD", "amount": 12345})))
        .into_string();
    assert!(
        kwd_html.contains("data-kxed-money-scale=\"3\""),
        "{kwd_html}"
    );
    assert!(kwd_html.contains(">KWD<"), "{kwd_html}");
    assert!(kwd_html.contains("value=\"12.345\""), "{kwd_html}");
    assert!(validator
        .run(&json!({"currency": "KWD", "amount": "12.345"}))
        .is_empty());
    assert!(validator
        .run(&json!({"currency": "KWD", "amount": "12.3456"}))
        .contains_key("amount"));
    assert_eq!(
        dehydrator.apply(&json!({"currency": "KWD", "amount": "12.345"}))["amount"],
        json!(12345)
    );

    // 4. USDT 后缀与 PKR / 自定义币种前缀
    let usdt_html = field
        .render_with_context(&base.for_record(&json!({"currency": "USDT", "amount": 9950})))
        .into_string();
    assert!(
        usdt_html.find("data-kxed-money-currency").unwrap() > usdt_html.find("<input").unwrap(),
        "USDT 应在后缀: {usdt_html}"
    );
    assert!(usdt_html.contains(">USDT<"), "{usdt_html}");
    assert!(usdt_html.contains("value=\"99.50\""), "{usdt_html}");

    let pkr_html = field
        .render_with_context(&base.for_record(&json!({"currency": "PKR", "amount": 10000})))
        .into_string();
    assert!(pkr_html.contains(">PKR<"), "{pkr_html}");
    assert!(pkr_html.contains("value=\"100.00\""), "{pkr_html}");

    // 5. XSS 与非法币种值安全降级（无前缀、默认 2 位小数、不注入原始字符）
    for bad in ["<script>alert(1)</script>", "USD\" onclick=x", "A", ""] {
        let html = field
            .render_with_context(&base.for_record(&json!({"currency": bad, "amount": 1234})))
            .into_string();
        assert!(!html.contains("data-kxed-money-currency"), "{bad}: {html}");
        assert!(!html.contains("<script>"), "{bad}: {html}");
        assert!(!html.contains("onclick=x"), "{bad}: {html}");
        assert!(
            html.contains("data-kxed-money-scale=\"2\""),
            "{bad}: {html}"
        );
        assert!(html.contains("value=\"12.34\""), "{bad}: {html}");
        assert!(validator
            .run(&json!({"currency": bad, "amount": "12.34"}))
            .is_empty());
        assert!(validator
            .run(&json!({"currency": bad, "amount": "12.345"}))
            .contains_key("amount"));
        assert_eq!(
            dehydrator.apply(&json!({"currency": bad, "amount": "12.34"}))["amount"],
            json!(1234)
        );
    }
}

#[test]
fn money_input_currency_field_falls_back_to_static_currency() {
    let field = MoneyInput::make("amount")
        .currency(Currency::from_static("KWD"))
        .currency_field("currency");
    let base = ClosureCtx::empty();
    let validator = Validator::new().field(&field);
    let dehydrator = Dehydrator::new().field(&field);

    // 动态币种命中时优先使用动态币种（JPY 0 位小数覆盖静态 KWD 3 位小数）
    let jpy_html = field
        .render_with_context(&base.for_record(&json!({"currency": "JPY", "amount": 2500})))
        .into_string();
    assert!(
        jpy_html.contains("data-kxed-money-scale=\"0\""),
        "{jpy_html}"
    );
    assert!(jpy_html.contains(">¥<"), "{jpy_html}");
    assert!(jpy_html.contains("value=\"2500\""), "{jpy_html}");
    assert_eq!(
        dehydrator.apply(&json!({"currency": "JPY", "amount": "2500"}))["amount"],
        json!(2500)
    );

    // 动态币种缺失或非法/XSS 时安全回退到静态兜底币种 KWD（3 位小数）
    for fallback_record in [
        json!({"amount": 12345}),
        json!({"currency": "", "amount": 12345}),
        json!({"currency": "<img onerror=alert(1)>", "amount": 12345}),
    ] {
        let html = field
            .render_with_context(&base.for_record(&fallback_record))
            .into_string();
        assert!(html.contains("data-kxed-money-scale=\"3\""), "{html}");
        assert!(html.contains(">KWD<"), "{html}");
        assert!(html.contains("value=\"12.345\""), "{html}");
        assert!(!html.contains("onerror="), "{html}");
    }
    assert!(validator
        .run(&json!({"currency": "<img onerror=alert(1)>", "amount": "12.345"}))
        .is_empty());
    assert!(validator
        .run(&json!({"currency": "<img onerror=alert(1)>", "amount": "12.3456"}))
        .contains_key("amount"));
    assert_eq!(
        dehydrator.apply(&json!({"currency": "", "amount": "12.345"}))["amount"],
        json!(12345)
    );
}
