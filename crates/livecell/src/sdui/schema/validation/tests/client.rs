//! 下发给浏览器的规则：能映射的规则文案与服务端逐字相同，不能保证等价的规则不下发。

use super::{render_ctx, text_field};
use crate::sdui::schema::validation::Rule;
use crate::sdui::schema::{ChoiceControlKind, Closure, Field};
use crate::sdui::{AttrBag, RenderSsr, render_to_string};
use serde_json::{Value, json};
use std::collections::BTreeMap;

fn published(field: &Field, state: &Value) -> Vec<Value> {
    let errors = BTreeMap::new();
    let viewer = crate::sdui::Viewer::anonymous();
    let ctx = render_ctx(&errors, state, &viewer);
    field
        .client_rules(&ctx.for_field("f", None))
        .map(|rules| serde_json::from_str(&rules).expect("data-livecell-rules 是 JSON 数组"))
        .unwrap_or_default()
}

fn server(field: &Field, state: &Value) -> Vec<String> {
    let errors = BTreeMap::new();
    let viewer = crate::sdui::Viewer::anonymous();
    field.validate(&render_ctx(&errors, state, &viewer))
}

fn field_with(rule: Rule) -> Field {
    let mut field = text_field("f");
    field.label = Some(Closure::value("Code".to_string()));
    field.rules.push(rule);
    field
}

#[test]
fn every_published_rule_carries_the_text_the_server_reports() {
    let cases = [
        (Rule::required(), json!("")),
        (Rule::min_length(3), json!("ab")),
        (Rule::max_length(3), json!("abcd")),
        (Rule::min_value(5.0), json!("1")),
        (Rule::max_value(5.5), json!("9")),
        (Rule::between(1.0, 5.0), json!("9")),
        (Rule::email(), json!("nope")),
        (Rule::url(), json!("nope")),
        (Rule::numeric(), json!("x")),
        (Rule::integer(), json!("1.5")),
        (Rule::regex("[a-z]+", "lowercase letters"), json!("1")),
        (Rule::alpha(), json!("1")),
        (Rule::alpha_num(), json!("-")),
        (Rule::alpha_dash(), json!("a b")),
        (
            Rule::min_length(3).message("Pick :attribute with 3+ chars"),
            json!("ab"),
        ),
    ];
    for (rule, failing) in cases {
        let key = rule.key();
        let field = field_with(rule);
        let state = json!({ "f": failing });
        let expected = server(&field, &state);
        assert_eq!(expected.len(), 1, "{key}: {expected:?}");
        let rules = published(&field, &state);
        assert!(!rules.is_empty(), "{key}");
        for entry in rules {
            assert_eq!(entry["message"], json!(expected[0]), "{key}: {entry}");
        }
    }
}

#[test]
fn field_level_overrides_and_the_declared_required_use_the_same_text() {
    let mut field = field_with(Rule::email());
    field.required = Closure::value(true);
    field
        .validation_messages
        .insert("email", Closure::value("Bad :attribute".to_string()));
    field.validation_attribute = Some(Closure::value("work address".to_string()));
    let state = json!({ "f": "" });
    let required = server(&field, &state);
    assert_eq!(required, vec!["The work address field is required"]);
    let rules = published(&field, &state);
    assert_eq!(
        rules,
        vec![
            json!({"rule": "required", "message": "The work address field is required"}),
            json!({"rule": "email", "message": "Bad work address"}),
        ]
    );
    assert_eq!(
        server(&field, &json!({ "f": "x" })),
        vec!["Bad work address"]
    );
}

#[test]
fn rules_publish_their_parameters_and_between_splits_into_two_bounds() {
    let mut field = text_field("f");
    field.rules.push(Rule::min_length(8));
    field.rules.push(Rule::between(1.0, 2.5));
    let rules = published(&field, &json!({}));
    let shape: Vec<(Value, Value)> = rules
        .iter()
        .map(|entry| (entry["rule"].clone(), entry["value"].clone()))
        .collect();
    assert_eq!(
        shape,
        vec![
            (json!("min_length"), json!(8)),
            (json!("min"), json!(1)),
            (json!("max"), json!(2.5)),
        ]
    );
    assert_eq!(rules[1]["message"], rules[2]["message"]);
}

#[test]
fn rules_the_browser_cannot_decide_identically_stay_on_the_server() {
    let state = json!({});
    for rule in [
        Rule::size(3),
        Rule::multiple_of(0.5),
        Rule::starts_with("a"),
        Rule::ends_with("z"),
        Rule::in_values(["a"]),
        Rule::not_in(["a"]),
        Rule::confirmed(),
        Rule::same("other"),
        Rule::different("other"),
        Rule::accepted(),
        Rule::declined(),
        Rule::http_url(),
        Rule::domain(),
        Rule::json_object(),
        Rule::minor_money_range(0, 1000),
        Rule::custom(|_, _| Ok(())),
    ] {
        let key = rule.key();
        assert!(published(&field_with(rule), &state).is_empty(), "{key}");
    }
}

#[test]
fn a_pattern_is_published_only_when_the_server_accepts_it_verbatim() {
    let state = json!({});
    let rules = published(&field_with(Rule::regex("[a-z]+", "lowercase")), &state);
    assert_eq!(rules[0]["rule"], json!("pattern"));
    assert_eq!(rules[0]["value"], json!("[a-z]+"));

    assert!(published(&field_with(Rule::regex("(?=a)a", "lookahead")), &state).is_empty());
    assert!(
        published(
            &field_with(Rule::regex("a".repeat(513), "too long")),
            &state
        )
        .is_empty()
    );

    let alpha = published(&field_with(Rule::alpha()), &state);
    assert_eq!(alpha[0]["value"], json!("[A-Za-z]+"));
}

#[test]
fn conditional_required_is_never_published_because_the_browser_does_not_recompute_it() {
    let field = field_with(Rule::required_if_equals("kind", "business"));
    assert!(published(&field, &json!({"kind": "business"})).is_empty());

    let unless = field_with(Rule::required_unless_equals("kind", "personal"));
    assert!(published(&unless, &json!({"kind": "business"})).is_empty());

    let mut closure = text_field("f");
    closure.required = Closure::new(|ctx| ctx.get("kind") == Some(&json!("business")));
    assert!(published(&closure, &json!({"kind": "business"})).is_empty());

    let mut constant = text_field("f");
    constant.required = Closure::value(true);
    assert_eq!(
        published(&constant, &json!({}))[0]["rule"],
        json!("required")
    );
}

#[test]
fn only_the_value_carrier_gets_the_rules_attribute() {
    let errors = BTreeMap::new();
    let state = json!({});
    let viewer = crate::sdui::Viewer::anonymous();
    let ctx = render_ctx(&errors, &state, &viewer);
    let render = |attributes: AttrBag| {
        render_to_string(|sink| {
            crate::view! { <div ..attributes></div> }.render_to(sink);
        })
    };

    let mut field = text_field("f");
    field.rules.push(Rule::required());
    let prepared = field.prepare(&ctx);
    assert!(render(prepared.control_attributes()).contains("data-livecell-rules="));
    assert!(
        render(prepared.choice_control_attributes(ChoiceControlKind::Checkbox))
            .contains("data-livecell-rules=")
    );
    assert!(
        !render(prepared.control_attributes_for("field:f.child")).contains("data-livecell-rules=")
    );

    let plain = text_field("g");
    assert!(!render(plain.prepare(&ctx).control_attributes()).contains("data-livecell-rules"));
}
