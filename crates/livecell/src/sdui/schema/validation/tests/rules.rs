//! 逐条规则的判定样例：每条内置规则各有一个通过与一个失败例子。判定走 `Field::validate`，与渲染共用同一条路径，因此空值放行、文案插值与去重都按真实字段语义生效。

use crate::sdui::schema::validation::Rule;
use crate::sdui::schema::{ClosureCtx, ElementKind, Field};
use crate::sdui::{RenderOperation, Viewer};
use serde_json::{Value, json};
use std::collections::BTreeMap;

/// 用一条规则判定 state 里名为 `name` 的字段，返回按声明顺序排列的失败文案。
fn judge(name: &str, state: Value, rule: Rule) -> Vec<String> {
    let errors = BTreeMap::new();
    let viewer = Viewer::anonymous();
    let ctx = ClosureCtx::for_render(&errors, &state, &viewer, RenderOperation::Event, false);
    let mut field = Field::new(name.to_string(), ElementKind::TEXT_INPUT);
    field.rules.push(rule);
    field.validate(&ctx)
}

fn accepts(name: &str, state: Value, rule: Rule) -> bool {
    judge(name, state, rule).is_empty()
}

fn rejects(name: &str, state: Value, rule: Rule) -> bool {
    !judge(name, state, rule).is_empty()
}
#[test]
fn the_required_family_decides_emptiness_against_its_companion_field() {
    assert!(accepts("name", json!({"name": "kxed"}), Rule::required()));
    assert!(rejects("name", json!({"name": "   "}), Rule::required()));

    let cn = json!({"country": "CN", "province": ""});
    let us = json!({"country": "US", "province": ""});
    assert!(rejects(
        "province",
        cn.clone(),
        Rule::required_if_equals("country", "CN")
    ));
    assert!(accepts(
        "province",
        us.clone(),
        Rule::required_if_equals("country", "CN")
    ));

    assert!(rejects(
        "province",
        us,
        Rule::required_unless_equals("country", "CN")
    ));
    assert!(accepts(
        "province",
        cn,
        Rule::required_unless_equals("country", "CN")
    ));
}

#[test]
fn consent_rules_read_the_checkbox_vocabulary_in_both_directions() {
    assert!(accepts("terms", json!({"terms": true}), Rule::accepted()));
    assert!(accepts("terms", json!({"terms": "on"}), Rule::accepted()));
    assert!(rejects("terms", json!({"terms": false}), Rule::accepted()));
    assert!(rejects("terms", json!({}), Rule::accepted()));

    assert!(accepts("ads", json!({"ads": "0"}), Rule::declined()));
    assert!(rejects("ads", json!({"ads": "1"}), Rule::declined()));
}

#[test]
fn length_rules_count_characters_for_text_and_elements_for_collections() {
    assert!(accepts("code", json!({"code": "abc"}), Rule::min_length(3)));
    assert!(rejects("code", json!({"code": "ab"}), Rule::min_length(3)));

    assert!(accepts("code", json!({"code": "abc"}), Rule::max_length(3)));
    assert!(rejects(
        "code",
        json!({"code": "abcd"}),
        Rule::max_length(3)
    ));

    assert!(accepts("pin", json!({"pin": "1234"}), Rule::size(4)));
    assert!(rejects("pin", json!({"pin": "123"}), Rule::size(4)));
    assert!(accepts("pin", json!({"pin": 4}), Rule::size(4)));
    assert!(accepts(
        "roles",
        json!({"roles": ["a", "b"]}),
        Rule::size(2)
    ));
    assert!(rejects("roles", json!({"roles": ["a"]}), Rule::size(2)));
    // 多字节文本按码位计数，一个中文字符不能算成三个。
    assert!(accepts(
        "note",
        json!({"note": "中文"}),
        Rule::max_length(2)
    ));
}

#[test]
fn numeric_rules_parse_the_store_text_before_comparing() {
    assert!(accepts("age", json!({"age": "18"}), Rule::min_value(18.0)));
    assert!(rejects("age", json!({"age": "17"}), Rule::min_value(18.0)));

    assert!(accepts("age", json!({"age": 60}), Rule::max_value(60.0)));
    assert!(rejects("age", json!({"age": 61}), Rule::max_value(60.0)));

    assert!(accepts(
        "age",
        json!({"age": "30"}),
        Rule::between(18.0, 60.0)
    ));
    assert!(rejects(
        "age",
        json!({"age": "70"}),
        Rule::between(18.0, 60.0)
    ));

    assert!(accepts(
        "price",
        json!({"price": "1.5"}),
        Rule::multiple_of(0.5)
    ));
    assert!(rejects(
        "price",
        json!({"price": "1.2"}),
        Rule::multiple_of(0.5)
    ));

    assert!(accepts("age", json!({"age": "1.5"}), Rule::numeric()));
    assert!(rejects("age", json!({"age": "1x"}), Rule::numeric()));

    assert!(accepts("age", json!({"age": "12"}), Rule::integer()));
    assert!(rejects("age", json!({"age": "1.5"}), Rule::integer()));
}

#[test]
fn shape_rules_agree_with_the_html_pattern_they_publish() {
    assert!(accepts(
        "mail",
        json!({"mail": "a@kxed.test"}),
        Rule::email()
    ));
    assert!(rejects("mail", json!({"mail": "a@kxed"}), Rule::email()));

    assert!(accepts(
        "site",
        json!({"site": "https://kxed.test/docs"}),
        Rule::url()
    ));
    assert!(rejects("site", json!({"site": "kxed.test"}), Rule::url()));

    let regex = || Rule::regex("[A-Z]{2}-\\d{4}", "两位字母加四位数字");
    assert!(accepts("code", json!({"code": "AB-1234"}), regex()));
    assert!(rejects("code", json!({"code": "ab-1234"}), regex()));

    assert!(accepts("word", json!({"word": "kxed"}), Rule::alpha()));
    assert!(rejects("word", json!({"word": "kxed1"}), Rule::alpha()));

    assert!(accepts("slug", json!({"slug": "kxed1"}), Rule::alpha_num()));
    assert!(rejects(
        "slug",
        json!({"slug": "kxed-1"}),
        Rule::alpha_num()
    ));

    assert!(accepts(
        "slug",
        json!({"slug": "kxed_1-a"}),
        Rule::alpha_dash()
    ));
    assert!(rejects(
        "slug",
        json!({"slug": "kxed 1"}),
        Rule::alpha_dash()
    ));
}

#[test]
fn affix_and_set_rules_compare_the_textual_value() {
    assert!(accepts(
        "key",
        json!({"key": "sk_live_1"}),
        Rule::starts_with("sk_")
    ));
    assert!(rejects(
        "key",
        json!({"key": "pk_live_1"}),
        Rule::starts_with("sk_")
    ));

    assert!(accepts(
        "file",
        json!({"file": "a.csv"}),
        Rule::ends_with(".csv")
    ));
    assert!(rejects(
        "file",
        json!({"file": "a.tsv"}),
        Rule::ends_with(".csv")
    ));

    let allowed = || Rule::in_values(["open", "closed"]);
    assert!(accepts("status", json!({"status": "open"}), allowed()));
    assert!(rejects("status", json!({"status": "draft"}), allowed()));

    let denied = || Rule::not_in(["root", "admin"]);
    assert!(accepts("user", json!({"user": "ops"}), denied()));
    assert!(rejects("user", json!({"user": "admin"}), denied()));
}

#[test]
fn cross_field_rules_resolve_their_companion_by_name() {
    let matched = json!({"password": "a", "password_confirmation": "a"});
    let mismatched = json!({"password": "a", "password_confirmation": "b"});
    assert!(accepts("password", matched.clone(), Rule::confirmed()));
    assert!(rejects("password", mismatched.clone(), Rule::confirmed()));

    assert!(accepts(
        "password",
        matched.clone(),
        Rule::same("password_confirmation")
    ));
    assert!(rejects(
        "password",
        mismatched.clone(),
        Rule::same("password_confirmation")
    ));

    assert!(accepts(
        "password",
        mismatched,
        Rule::different("password_confirmation")
    ));
    assert!(rejects(
        "password",
        matched,
        Rule::different("password_confirmation")
    ));
}

#[test]
fn custom_rules_are_judged_on_empty_values_too_and_carry_their_own_key() {
    fn reserved(value: Option<&Value>, ctx: &ClosureCtx<'_>) -> Result<(), String> {
        let owner = ctx.get("owner").and_then(Value::as_str).unwrap_or_default();
        match value.and_then(Value::as_str) {
            Some(text) if text == owner => Err("不能与 owner 相同".to_string()),
            _ => Ok(()),
        }
    }
    assert!(accepts(
        "team",
        json!({"team": "ops", "owner": "root"}),
        Rule::custom(reserved)
    ));
    assert_eq!(
        judge(
            "team",
            json!({"team": "root", "owner": "root"}),
            Rule::custom(reserved)
        ),
        vec!["不能与 owner 相同"]
    );

    // custom 属于隐含必填家族：空值也要进判定，否则「必须填点什么」这类规则会被跳过。
    assert_eq!(
        judge(
            "team",
            json!({}),
            Rule::custom_with_key("team_shape", missing_is_an_error)
        ),
        vec!["team 缺席"]
    );
    assert_eq!(
        Rule::custom_with_key("team_shape", missing_is_an_error).key(),
        "team_shape"
    );
}

fn missing_is_an_error(value: Option<&Value>, _: &ClosureCtx<'_>) -> Result<(), String> {
    match value {
        None => Err(":attribute 缺席".to_string()),
        Some(_) => Ok(()),
    }
}

#[test]
fn business_rules_validate_http_url_domain_json_object_and_minor_money_range() {
    assert_eq!(Rule::http_url().key(), "http_url");
    assert!(accepts(
        "endpoint",
        json!({"endpoint": "https://api.example.com/v1/hook?token=1"}),
        Rule::http_url()
    ));
    assert!(accepts(
        "endpoint",
        json!({"endpoint": "http://127.0.0.1:8080/health"}),
        Rule::http_url()
    ));
    assert!(accepts(
        "endpoint",
        json!({"endpoint": "http://[::1]:8080/health"}),
        Rule::http_url()
    ));
    assert!(accepts(
        "endpoint",
        json!({"endpoint": ""}),
        Rule::http_url()
    ));
    assert!(rejects(
        "endpoint",
        json!({"endpoint": "ftp://example.com/file"}),
        Rule::http_url()
    ));
    assert!(rejects(
        "endpoint",
        json!({"endpoint": "javascript:alert(1)"}),
        Rule::http_url()
    ));
    assert!(rejects(
        "endpoint",
        json!({"endpoint": "https://"}),
        Rule::http_url()
    ));
    assert!(rejects(
        "endpoint",
        json!({"endpoint": "https://example.com:0/path"}),
        Rule::http_url()
    ));
    assert!(rejects(
        "endpoint",
        json!({"endpoint": "https://example.com/a b"}),
        Rule::http_url()
    ));

    assert_eq!(Rule::domain().key(), "domain");
    assert!(accepts(
        "host",
        json!({"host": "example.com"}),
        Rule::domain()
    ));
    assert!(accepts(
        "host",
        json!({"host": "api-1.sub.example.co.uk"}),
        Rule::domain()
    ));
    assert!(accepts("host", json!({"host": ""}), Rule::domain()));
    assert!(rejects(
        "host",
        json!({"host": "localhost"}),
        Rule::domain()
    ));
    assert!(rejects("host", json!({"host": "1.2.3.4"}), Rule::domain()));
    assert!(rejects(
        "host",
        json!({"host": "https://example.com"}),
        Rule::domain()
    ));
    assert!(rejects(
        "host",
        json!({"host": "-bad.example.com"}),
        Rule::domain()
    ));
    assert!(rejects(
        "host",
        json!({"host": "example.com."}),
        Rule::domain()
    ));
    assert!(rejects(
        "host",
        json!({"host": "example.c"}),
        Rule::domain()
    ));

    assert_eq!(Rule::json_object().key(), "json_object");
    assert!(accepts(
        "payload",
        json!({"payload": "{}"}),
        Rule::json_object()
    ));
    assert!(accepts(
        "payload",
        json!({"payload": " {\"a\": 1, \"b\": [true]} "}),
        Rule::json_object()
    ));
    assert!(accepts(
        "payload",
        json!({"payload": {"a": 1}}),
        Rule::json_object()
    ));
    assert!(accepts(
        "payload",
        json!({"payload": ""}),
        Rule::json_object()
    ));
    assert!(rejects(
        "payload",
        json!({"payload": "[1, 2, 3]"}),
        Rule::json_object()
    ));
    assert!(rejects(
        "payload",
        json!({"payload": "123"}),
        Rule::json_object()
    ));
    assert!(rejects(
        "payload",
        json!({"payload": "{bad json"}),
        Rule::json_object()
    ));
    assert!(rejects(
        "payload",
        json!({"payload": [1, 2]}),
        Rule::json_object()
    ));

    assert_eq!(
        Rule::minor_money_range(100, 10_000).key(),
        "minor_money_range"
    );
    assert!(accepts(
        "amount_cents",
        json!({"amount_cents": 100}),
        Rule::minor_money_range(100, 10_000)
    ));
    assert!(accepts(
        "amount_cents",
        json!({"amount_cents": "10000"}),
        Rule::minor_money_range(100, 10_000)
    ));
    assert!(accepts(
        "amount_cents",
        json!({"amount_cents": ""}),
        Rule::minor_money_range(100, 10_000)
    ));
    assert!(rejects(
        "amount_cents",
        json!({"amount_cents": 99}),
        Rule::minor_money_range(100, 10_000)
    ));
    assert!(rejects(
        "amount_cents",
        json!({"amount_cents": "10001"}),
        Rule::minor_money_range(100, 10_000)
    ));
    assert!(rejects(
        "amount_cents",
        json!({"amount_cents": "100.5"}),
        Rule::minor_money_range(100, 10_000)
    ));
    assert!(rejects(
        "amount_cents",
        json!({"amount_cents": 100.5}),
        Rule::minor_money_range(100, 10_000)
    ));
    assert!(rejects(
        "amount_cents",
        json!({"amount_cents": "abc"}),
        Rule::minor_money_range(100, 10_000)
    ));
}

#[test]
fn business_rules_localize_default_messages_without_trailing_punctuation() {
    use crate::sdui::{Locale, RenderCtx};

    for (tag, expected_http, expected_domain, expected_json, expected_money) in [
        (
            "zh-CN",
            "HTTP 或 HTTPS 网址",
            "有效的域名",
            "JSON 对象",
            "100 到 500 之间的整数金额",
        ),
        (
            "en",
            "HTTP or HTTPS URL",
            "valid domain name",
            "valid JSON object",
            "between 100 and 500",
        ),
    ] {
        let locale = Locale::parse(tag).unwrap();
        let page = RenderCtx::new("p", 0).with_locale(&locale, None);
        let errors = BTreeMap::new();
        let viewer = Viewer::anonymous();
        let run = |rule: Rule, val: Value| {
            let state = json!({"v": val});
            let ctx =
                ClosureCtx::for_render(&errors, &state, &viewer, RenderOperation::Event, false)
                    .with_page_language(page);
            let mut field = Field::new("v".to_string(), ElementKind::TEXT_INPUT);
            field.rules.push(rule);
            field.validate(&ctx)
        };

        let http_msg = run(Rule::http_url(), json!("ftp://bad"))[0].clone();
        assert!(http_msg.contains(expected_http), "{tag}: {http_msg}");
        assert!(!http_msg.ends_with('.') && !http_msg.ends_with('。'));

        let domain_msg = run(Rule::domain(), json!("bad"))[0].clone();
        assert!(domain_msg.contains(expected_domain), "{tag}: {domain_msg}");
        assert!(!domain_msg.ends_with('.') && !domain_msg.ends_with('。'));

        let json_msg = run(Rule::json_object(), json!("[1]"))[0].clone();
        assert!(json_msg.contains(expected_json), "{tag}: {json_msg}");
        assert!(!json_msg.ends_with('.') && !json_msg.ends_with('。'));

        let money_msg = run(Rule::minor_money_range(100, 500), json!("999"))[0].clone();
        assert!(money_msg.contains(expected_money), "{tag}: {money_msg}");
        assert!(!money_msg.ends_with('.') && !money_msg.ends_with('。'));
    }
}
