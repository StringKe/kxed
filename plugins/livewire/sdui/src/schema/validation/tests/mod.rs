//! 校验 DSL 的合同验证。逐条规则的判定样例在 `rules`，控件属性映射在 `attributes`。

mod attributes;
mod rules;

use super::*;
use crate::schema::{Closure, ElementKind, Field};
use crate::{HtmlDiv, RenderOperation, ToHtml, Viewer};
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
fn rules_report_chinese_messages_named_after_the_label() {
    let errors = BTreeMap::new();
    let state = json!({"email": "nope", "age": "3"});
    let viewer = Viewer::anonymous();
    let ctx = render_ctx(&errors, &state, &viewer);

    let mut email = text_field("email");
    email.label = Some(Closure::value("邮箱".to_string()));
    email.rules.push(Rule::email());
    assert_eq!(email.validate(&ctx), vec!["邮箱 必须是有效的邮箱地址。"]);

    let mut age = text_field("age");
    age.validation_attribute = Some(Closure::value("年龄".to_string()));
    age.rules.push(Rule::min_value(18.0));
    assert_eq!(age.validate(&ctx), vec!["年龄 不能小于 18。"]);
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
    assert_eq!(mandatory.validate(&ctx), vec!["nickname 不能为空。"]);
}

#[test]
fn cross_field_rules_read_the_whole_state() {
    let errors = BTreeMap::new();
    let state =
        json!({"country": "CN", "province": "", "password": "a", "password_confirmation": "b"});
    let viewer = Viewer::anonymous();
    let ctx = render_ctx(&errors, &state, &viewer);

    let mut province = text_field("province");
    province.rules.push(Rule::required_if("country", "CN"));
    assert_eq!(
        province.validate(&ctx),
        vec!["province 在 country 为 CN 时不能为空。"]
    );
    assert!(province.is_required(&ctx));

    let mut password = text_field("password");
    password.rules.push(Rule::confirmed());
    assert_eq!(password.validate(&ctx), vec!["password 两次输入不一致。"]);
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
    code.rules
        .push(Rule::regex("[A-Z]{2}-\\d{4}", "两位字母加四位数字"));
    assert!(code.validate(&ctx).is_empty());

    let mut loose = text_field("loose");
    loose
        .rules
        .push(Rule::regex("[A-Z]{2}-\\d{4}", "两位字母加四位数字"));
    assert_eq!(
        loose.validate(&ctx),
        vec!["loose 格式不正确，需要两位字母加四位数字。"]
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
    let html = HtmlDiv::new()
        .with_attributes(field.prepare(&ctx).control_attributes())
        .to_html()
        .into_string();
    assert!(html.contains("minlength=\"2\""), "{html}");
    assert!(html.contains("maxlength=\"8\""), "{html}");
    assert!(html.contains("min=\"1\""), "{html}");
    assert!(html.contains("max=\"10\""), "{html}");
    assert!(html.contains("pattern=\"[a-z]+\""), "{html}");
    assert!(html.contains(" required"), "{html}");
    assert!(html.contains("aria-required=\"true\""), "{html}");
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
        Some(&vec!["email 必须是有效的邮箱地址。".to_string()])
    );
    assert!(!Validator::new().field(&email).is_valid(&state));
    assert!(Validator::new().field(&name).is_valid(&state));
}
