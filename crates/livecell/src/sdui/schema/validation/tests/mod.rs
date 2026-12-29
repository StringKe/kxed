//! 校验 DSL 的合同验证。逐条规则的判定样例在 `rules`，控件属性映射在 `attributes`。

mod attributes;
mod business_rules;
mod client;
mod constraints;
mod derived;
mod rules;

use super::*;
use crate::sdui::schema::{Closure, ElementKind, Field};
use crate::sdui::{RenderOperation, RenderSsr, Viewer, render_to_string};
use serde_json::json;
use std::collections::BTreeMap;

fn render_ctx<'a>(
    errors: &'a BTreeMap<String, Vec<String>>,
    state: &'a Value,
    viewer: &'a Viewer,
) -> ClosureCtx<'a> {
    ClosureCtx::for_render(errors, state, viewer, RenderOperation::Event, false)
}

fn text_field(name: &str) -> Field {
    Field::new(name.to_string(), ElementKind::TEXT_INPUT)
}

#[test]
fn rules_report_english_messages_named_after_the_label() {
    let errors = BTreeMap::new();
    let state = json!({"email": "nope", "age": "3"});
    let viewer = Viewer::anonymous();
    let ctx = render_ctx(&errors, &state, &viewer);

    let mut email = text_field("email");
    email.label = Some(Closure::value("Work email".to_string()));
    email.rules.push(Rule::email());
    assert_eq!(
        email.validate(&ctx),
        vec!["The Work email field must be a valid email address"]
    );

    let mut age = text_field("age");
    age.validation_attribute = Some(Closure::value("age in years".to_string()));
    age.rules.push(Rule::min_value(18.0));
    assert_eq!(
        age.validate(&ctx),
        vec!["The age in years field must be at least 18"]
    );
}

/// 规则边界在 en 与 zh-CN 下都不按语言分组：端口上限写 65535，年份范围写 1900 到 2100。
#[test]
fn rule_bounds_are_not_grouped_in_any_locale() {
    let errors = BTreeMap::new();
    let state = json!({"port": "70000", "year": "1800"});
    let viewer = Viewer::anonymous();
    let zh = crate::sdui::i18n::Locale::parse("zh-CN").unwrap();
    let english = crate::sdui::i18n::Locale::en();
    for (locale, port, year) in [
        (
            &english,
            "The port field must not be greater than 65535",
            "The year field must be between 1900 and 2100",
        ),
        (&zh, "port不能大于 65535", "year必须在 1900 到 2100 之间"),
    ] {
        let ctx = render_ctx(&errors, &state, &viewer).with_language(locale, None);
        let mut port_field = text_field("port");
        port_field.rules.push(Rule::max_value(65535.0));
        assert_eq!(port_field.validate(&ctx), vec![port]);
        let mut year_field = text_field("year");
        year_field.rules.push(Rule::between(1900.0, 2100.0));
        assert_eq!(year_field.validate(&ctx), vec![year]);
    }
}

#[test]
fn empty_values_only_trip_the_implicit_rules() {
    let errors = BTreeMap::new();
    let state = json!({"nickname": ""});
    let viewer = Viewer::anonymous();
    let ctx = render_ctx(&errors, &state, &viewer);

    let mut optional = text_field("nickname");
    optional.rules.push(Rule::min_length(3));
    optional.rules.push(Rule::email());
    assert!(optional.validate(&ctx).is_empty());

    let mut mandatory = text_field("nickname");
    mandatory.required = Closure::value(true);
    mandatory.rules.push(Rule::min_length(3));
    assert_eq!(
        mandatory.validate(&ctx),
        vec!["The nickname field is required"]
    );
}

#[test]
fn cross_field_rules_read_the_whole_state() {
    let errors = BTreeMap::new();
    let state =
        json!({"country": "CN", "province": "", "password": "a", "password_confirmation": "b"});
    let viewer = Viewer::anonymous();
    let ctx = render_ctx(&errors, &state, &viewer);

    let mut province = text_field("province");
    province
        .rules
        .push(Rule::required_if_equals("country", "CN"));
    assert_eq!(
        province.validate(&ctx),
        vec!["The province field is required when country is CN"]
    );
    assert!(province.is_required(&ctx));

    let mut password = text_field("password");
    password.rules.push(Rule::confirmed());
    assert_eq!(
        password.validate(&ctx),
        vec!["The password field confirmation does not match"]
    );
}

#[test]
fn custom_rules_and_message_overrides_win_over_defaults() {
    let errors = BTreeMap::new();
    let state = json!({"slug": "Bad Slug", "reserved": "admin"});
    let viewer = Viewer::anonymous();
    let ctx = render_ctx(&errors, &state, &viewer);

    let mut slug = text_field("slug");
    slug.rules.push(Rule::custom(
        |value: Option<&Value>, ctx: &ClosureCtx<'_>| -> Result<(), String> {
            let taken = ctx.get("reserved").and_then(Value::as_str) == Some("admin");
            match value.and_then(Value::as_str) {
                Some(text) if text.contains(' ') && taken => Err("slug 不能有空格".to_string()),
                _ => Ok(()),
            }
        },
    ));
    assert_eq!(slug.validate(&ctx), vec!["slug 不能有空格"]);

    let mut overridden = text_field("slug");
    overridden
        .rules
        .push(Rule::alpha().message(":attribute 只收字母"));
    assert_eq!(overridden.validate(&ctx), vec!["slug 只收字母"]);

    let mut keyed = text_field("slug");
    keyed.rules.push(Rule::alpha());
    keyed
        .validation_messages
        .insert("alpha", Closure::value("按 key 覆盖".to_string()));
    assert_eq!(keyed.validate(&ctx), vec!["按 key 覆盖"]);
}

#[test]
fn regex_rule_matches_the_html_pattern_semantics() {
    let errors = BTreeMap::new();
    let state = json!({"code": "AB-1234", "loose": "AB-1234x"});
    let viewer = Viewer::anonymous();
    let ctx = render_ctx(&errors, &state, &viewer);

    let mut code = text_field("code");
    code.rules.push(Rule::regex(
        "[A-Z]{2}-\\d{4}",
        "two letters and four digits",
    ));
    assert!(code.validate(&ctx).is_empty());

    let mut loose = text_field("loose");
    loose.rules.push(Rule::regex(
        "[A-Z]{2}-\\d{4}",
        "two letters and four digits",
    ));
    assert_eq!(
        loose.validate(&ctx),
        vec!["The loose field format is invalid; expected two letters and four digits"]
    );
}

#[test]
fn alternation_groups_and_unsupported_syntax_are_decided_the_same_way_every_time() {
    assert!(pattern::matches("(?:ab)+c", "ababc"));
    assert!(!pattern::matches("(?:ab)+c", "abac"));
    assert!(pattern::matches("a|bc", "bc"));
    assert!(pattern::matches("[^0-9]+", "abc"));
    assert!(!pattern::matches("[^0-9]+", "ab1"));
    assert!(pattern::matches("\\d{2,4}", "123"));
    assert!(!pattern::matches("\\d{2,4}", "1"));
    // lookahead 不在支持的子集里，判定必须是不通过而不是放行。
    assert!(!pattern::matches("(?=a)a", "a"));
    assert!(!pattern::matches("a\\bc", "abc"));
}

/// 浏览器用 `v` flag 编译 `pattern`，语法不合法时整条约束被静默忽略；服务端必须拒绝同一批写法，否则只有服务端在判定。
#[test]
fn patterns_the_browser_v_flag_rejects_are_rejected_on_the_server_too() {
    for invalid in [
        "[a-z-]+", "[-a]", "[a-]", "[a(]", "[a|b]", "[a{]", "[a/]", "[a&&b]", "[a--b]", "a]", "a}",
        "\\-", "\\@", "^*",
    ] {
        assert!(!pattern::matches(invalid, "a"), "{invalid}");
    }
    assert!(pattern::matches("[a-z\\-]+", "a-b"));
    assert!(pattern::matches("[\\(\\)\\|\\{\\}\\/\\&]+", "(|{/&"));
    assert!(pattern::matches("\\(\\)\\.\\/", "()./"));
}

/// 服务端的 `.` 与 `\s` 与浏览器同义：`.` 不吃任何行终止符，`\s` 覆盖 BOM 而不含 NEL。
#[test]
fn dot_and_space_classes_follow_the_browser_definitions() {
    for terminator in ["\n", "\r", "\u{2028}", "\u{2029}"] {
        assert!(!pattern::matches(".", terminator), "{terminator:?}");
    }
    assert!(pattern::matches(".", "\u{85}"));
    assert!(pattern::matches("\\s", "\u{FEFF}"));
    assert!(!pattern::matches("\\s", "\u{85}"));
    assert!(pattern::matches("\\w\\d", "_7"));
    assert!(!pattern::matches("\\w", "é"));
}

/// 三条 fail-closed 上限：pattern 长度、被测文本长度与编译后自动机体积，超限时哪怕语义上能匹配也判不通过。
#[test]
fn pattern_text_and_program_limits_fail_closed() {
    let longest_pattern = "a".repeat(512);
    assert!(pattern::matches(&longest_pattern, &"a".repeat(512)));
    assert!(!pattern::matches(
        &format!("{longest_pattern}a"),
        &"a".repeat(513)
    ));

    assert!(pattern::matches("[a-z]+", &"a".repeat(4096)));
    assert!(!pattern::matches("[a-z]+", &"a".repeat(4097)));

    let bounded = "(?:(?:[a-z]{0,9}){0,9}){0,9}";
    assert!(pattern::matches(bounded, "abc"));
    let oversized = "(?:(?:(?:[a-z]{0,99}){0,99}){0,99}){0,99}";
    assert!(!pattern::matches(oversized, "abc"));
}

/// 分组量词逐轮匹配到文本上限也不能耗尽线程栈：测试线程与 tokio worker 同为 2 MiB 栈。
#[test]
fn group_quantifiers_decide_the_longest_accepted_text_without_exhausting_the_stack() {
    let longest = "a".repeat(4096);
    assert!(pattern::matches("(?:[a-z])+", &longest));
    assert!(pattern::matches("(?:a|b)*", &longest));
    assert!(!pattern::matches(
        "(?:[a-z])+",
        &format!("{}1", "a".repeat(4095))
    ));
}

#[test]
fn rules_drive_the_control_attributes_they_declare() {
    let errors = BTreeMap::new();
    let state = json!({});
    let viewer = Viewer::anonymous();
    let ctx = render_ctx(&errors, &state, &viewer);

    let mut field = text_field("code");
    field.rules.push(Rule::min_length(2));
    field.rules.push(Rule::max_length(8));
    field.rules.push(Rule::between(1.0, 10.0));
    field.rules.push(Rule::regex("[a-z]+", "小写字母"));
    field.rules.push(Rule::required());
    let attrs = field.prepare(&ctx).control_attributes();
    let html = render_to_string(|sink| {
        crate::view! { <div ..attrs></div> }.render_to(sink);
    });
    assert!(html.contains("minlength=\"2\""), "{html}");
    assert!(html.contains("maxlength=\"8\""), "{html}");
    assert!(html.contains("min=\"1\""), "{html}");
    assert!(html.contains("max=\"10\""), "{html}");
    assert!(html.contains("pattern=\"[a-z]+\""), "{html}");
    assert!(html.contains(" required"), "{html}");
    assert!(html.contains("aria-required=\"true\""), "{html}");
}

/// 条件显示的字段在不可见时不渲染：错误无处显示，隐藏前写入的值也不该被保存。
#[test]
fn hidden_fields_are_neither_validated_nor_submitted() {
    let company = || {
        crate::sdui::TextInput::make("company")
            .required()
            .visible(|ctx: &ClosureCtx<'_>| {
                ctx.get("type").and_then(Value::as_str) == Some("business")
            })
    };
    let personal = json!({"type": "personal", "company": ""});
    assert!(Validator::new().field(&company()).run(&personal).is_empty());
    let stale = json!({"type": "personal", "company": "Acme"});
    let submitted = crate::sdui::schema::Dehydrator::new()
        .field(&company())
        .apply(&stale);
    assert_eq!(submitted, json!({"type": "personal"}));

    let business = json!({"type": "business", "company": ""});
    assert_eq!(Validator::new().field(&company()).run(&business).len(), 1);
    let filled = json!({"type": "business", "company": "Acme"});
    let submitted = crate::sdui::schema::Dehydrator::new()
        .field(&company())
        .apply(&filled);
    assert_eq!(submitted, filled);

    let kept = crate::sdui::schema::Dehydrator::new()
        .field(&company().saved(true))
        .apply(&stale);
    assert_eq!(kept, stale);
}

#[test]
fn the_batch_validator_keys_errors_by_qualified_field_name() {
    let state = json!({"email": "nope", "name": "ok"});
    let mut email = text_field("email");
    email.rules.push(Rule::email());
    let mut name = text_field("name");
    name.required = Closure::value(true);

    let errors = Validator::new().field(&email).field(&name).run(&state);
    assert_eq!(errors.len(), 1);
    assert_eq!(
        errors.get("email"),
        Some(&vec![
            "The email field must be a valid email address".to_string()
        ])
    );
    assert!(!Validator::new().field(&email).is_valid(&state));
    assert!(Validator::new().field(&name).is_valid(&state));
}
