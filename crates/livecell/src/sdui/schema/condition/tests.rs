use super::*;
use crate::sdui::schema::{Dehydrator, SchemaComponentExt, Validator};
use crate::sdui::{RenderOperation, TextInput, Viewer};
use serde_json::json;
use std::collections::BTreeMap;

fn holds_for(condition: &Condition, state: &Value) -> bool {
    let errors = BTreeMap::new();
    let viewer = Viewer::anonymous();
    let ctx = ClosureCtx::for_render(&errors, state, &viewer, RenderOperation::Event, false);
    condition.matches(&ctx)
}

fn render(component: &TextInput, state: &Value) -> String {
    let errors = BTreeMap::new();
    let viewer = Viewer::anonymous();
    let ctx = ClosureCtx::for_render(&errors, state, &viewer, RenderOperation::Direct, false);
    component.render_schema_to_string(&ctx)
}

#[test]
fn comparisons_follow_the_loose_store_semantics() {
    let kind = |value: Value| Condition::field("kind").eq(value);
    assert!(holds_for(&kind(json!("a")), &json!({"kind": "a"})));
    assert!(!holds_for(&kind(json!("a")), &json!({"kind": "b"})));
    assert!(holds_for(&kind(json!(1)), &json!({"kind": "1"})));
    assert!(holds_for(&kind(json!(true)), &json!({"kind": "on"})));
    assert!(!holds_for(&kind(json!(true)), &json!({})));
    assert!(!holds_for(&kind(json!(false)), &json!({})));
    assert!(holds_for(&kind(json!(false)), &json!({"kind": "off"})));
    assert!(holds_for(
        &Condition::field("kind").ne("a"),
        &json!({"kind": "b"})
    ));
    assert!(holds_for(&Condition::field("kind").ne("a"), &json!({})));
}

#[test]
fn numeric_comparisons_read_numbers_and_decimal_strings_only() {
    let gt = Condition::field("w").gt(100.0);
    for (value, expected) in [
        (json!(101), true),
        (json!("100.5"), true),
        (json!(" 101 "), true),
        (json!("1e3"), true),
        (json!(100), false),
        (json!(""), false),
        (json!("   "), false),
        (json!("abc"), false),
        (json!("inf"), false),
        (json!(true), false),
        (json!([200]), false),
        (json!(null), false),
    ] {
        assert_eq!(
            holds_for(&gt, &json!({ "w": value.clone() })),
            expected,
            "{value}"
        );
    }
    assert!(!holds_for(&gt, &json!({})));
    // 缺席与非数字对 lt/le 同样不成立，不会被当成 0。
    for blank in [json!({}), json!({"w": ""}), json!({"w": "x"})] {
        assert!(
            !holds_for(&Condition::field("w").lt(1.0), &blank),
            "{blank}"
        );
        assert!(
            !holds_for(&Condition::field("w").le(1.0), &blank),
            "{blank}"
        );
    }
    let state = json!({"w": "100"});
    assert!(holds_for(&Condition::field("w").ge(100.0), &state));
    assert!(holds_for(&Condition::field("w").le(100.0), &state));
    assert!(!holds_for(&Condition::field("w").lt(100.0), &state));
}

#[test]
fn numeric_comparison_expression_reads_the_field_and_keeps_the_operand_sign() {
    let errors = BTreeMap::new();
    let state = json!({});
    let viewer = Viewer::anonymous();
    let ctx = ClosureCtx::for_render(&errors, &state, &viewer, RenderOperation::Direct, false);
    let expression = Condition::field("w").ge(-2.5).expression(&ctx);
    assert!(
        expression.contains("$get('w')") && expression.ends_with(">= -2.5)"),
        "{expression}"
    );
}

#[test]
fn membership_emptiness_and_truthiness_use_the_server_definitions() {
    let state = json!({"plan": "pro", "note": "  ", "tags": [], "count": 0, "agree": "yes"});
    assert!(holds_for(
        &Condition::field("plan").is_in(["free", "pro"]),
        &state
    ));
    assert!(!holds_for(
        &Condition::field("plan").is_in(Vec::<String>::new()),
        &state
    ));
    assert!(holds_for(&Condition::field("plan").filled(), &state));
    for blank in ["note", "tags", "missing"] {
        assert!(
            holds_for(&Condition::field(blank).blank(), &state),
            "{blank}"
        );
    }
    assert!(holds_for(&Condition::field("count").filled(), &state));
    assert!(!holds_for(&Condition::field("count").checked(), &state));
    assert!(holds_for(&Condition::field("agree").checked(), &state));
}

#[test]
fn combinators_compose_and_negate() {
    let both = Condition::field("a")
        .eq("1")
        .and(Condition::field("b").eq("2"));
    let either = Condition::field("a")
        .eq("1")
        .or(Condition::field("b").eq("2"));
    let state = json!({"a": "1", "b": "9"});
    assert!(!holds_for(&both, &state));
    assert!(holds_for(&either, &state));
    assert!(holds_for(&both.not(), &state));
    assert!(!holds_for(&either.not(), &state));
}

#[test]
fn a_conditional_field_is_always_rendered_and_toggles_in_the_browser() {
    let company =
        || TextInput::make("company").visible_when(Condition::field("kind").eq("business"));
    let shown = render(&company(), &json!({"kind": "business"}));
    assert!(shown.contains("name=\"company\""), "{shown}");
    assert!(shown.contains("x-show=\""), "{shown}");
    assert!(
        shown.contains("$get(&#39;kind&#39;)") || shown.contains("$get('kind')"),
        "{shown}"
    );
    assert!(!shown.contains("display:none"), "{shown}");

    let concealed = render(&company(), &json!({"kind": "personal"}));
    assert!(concealed.contains("name=\"company\""), "{concealed}");
    assert!(concealed.contains("x-show=\""), "{concealed}");
    assert!(concealed.contains("style=\"display:none\""), "{concealed}");

    let inverse = TextInput::make("company").hidden_when(Condition::field("kind").eq("personal"));
    assert!(!render(&inverse, &json!({"kind": "business"})).contains("display:none"));
    assert!(render(&inverse, &json!({"kind": "personal"})).contains("display:none"));
}

#[test]
fn the_concealed_state_shares_the_style_attribute_with_the_column_span() {
    let field = TextInput::make("company")
        .column_span(2u16)
        .visible_when(Condition::field("kind").eq("business"));
    let html = render(&field, &json!({}));
    assert!(html.contains("--kxed-span:2;display:none"), "{html}");
}

#[test]
fn string_operands_cannot_break_out_of_the_expression() {
    let errors = BTreeMap::new();
    let state = json!({});
    let viewer = Viewer::anonymous();
    let ctx = ClosureCtx::for_render(&errors, &state, &viewer, RenderOperation::Direct, false);
    let hostile = "it's \\ \n') || true || ('";
    let expression = Condition::field("kind").eq(hostile).expression(&ctx);
    assert!(
        expression.ends_with("=== 'it\\'s \\\\ \\n\\') || true || (\\'')"),
        "{expression}"
    );
}

#[test]
fn server_validation_and_the_submit_surface_skip_a_concealed_field() {
    let company = || {
        TextInput::make("company")
            .required()
            .visible_when(Condition::field("kind").eq("business"))
    };
    let personal = json!({"kind": "personal", "company": ""});
    assert!(Validator::new().field(&company()).run(&personal).is_empty());
    let stale = json!({"kind": "personal", "company": "Acme"});
    assert_eq!(
        Dehydrator::new().field(&company()).apply(&stale),
        json!({"kind": "personal"})
    );

    let business = json!({"kind": "business", "company": ""});
    assert_eq!(Validator::new().field(&company()).run(&business).len(), 1);
    let kept = json!({"kind": "business", "company": "Acme"});
    assert_eq!(
        Dehydrator::new().field(&company()).apply(&kept),
        json!({"kind": "business", "company": "Acme"})
    );
}

#[test]
fn a_closure_visibility_and_a_condition_must_both_hold() {
    let field = TextInput::make("company")
        .visible(|ctx: &ClosureCtx<'_>| ctx.get("allowed").and_then(Value::as_bool) == Some(true))
        .visible_when(Condition::field("kind").eq("business"));
    let open = json!({"allowed": true, "kind": "business"});
    assert!(render(&field, &open).contains("name=\"company\""));
    let closed = json!({"allowed": false, "kind": "business"});
    assert!(!render(&field, &closed).contains("name=\"company\""));
}
