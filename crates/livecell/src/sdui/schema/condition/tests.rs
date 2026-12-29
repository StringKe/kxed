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

fn encoded(condition: &Condition, state: &Value) -> Value {
    let errors = BTreeMap::new();
    let viewer = Viewer::anonymous();
    let ctx = ClosureCtx::for_render(&errors, state, &viewer, RenderOperation::Direct, false);
    encode(&condition.0, &ctx)
}

/// 用公开的构造方法拼出样例里那棵条件树。
fn build(node: &Value) -> Condition {
    let list = |nodes: &Value| -> Vec<Condition> {
        nodes.as_array().expect("nodes").iter().map(build).collect()
    };
    let field = || Condition::field(node[1].as_str().expect("path"));
    let bound = || node[2].as_f64().expect("bound");
    match node[0].as_str().expect("op") {
        "eq" if node[3].is_number() => field().eq(node[3].clone()),
        "eq" => field().eq(node[2].clone()),
        "filled" => field().filled(),
        "checked" => field().checked(),
        ">" => field().gt(bound()),
        ">=" => field().ge(bound()),
        "<" => field().lt(bound()),
        "<=" => field().le(bound()),
        "and" => list(&node[1])
            .into_iter()
            .fold(Condition(Node::All(Vec::new())), Condition::and),
        "or" => list(&node[1])
            .into_iter()
            .fold(Condition(Node::Any(Vec::new())), Condition::or),
        "not" => build(&node[1]).not(),
        op => panic!("unknown op {op}"),
    }
}

/// 浏览器端 `condition.test.mjs` 读同一份样例。
#[test]
fn every_shared_case_encodes_and_holds_as_in_the_browser() {
    let path = concat!(
        env!("CARGO_MANIFEST_DIR"),
        "/web/tests/fixtures/condition-cases.json"
    );
    let cases: Vec<Value> =
        serde_json::from_str(&std::fs::read_to_string(path).expect("cases")).expect("cases");
    assert!(!cases.is_empty());
    for case in &cases {
        let condition = build(&case["condition"]);
        let state = &case["state"];
        assert_eq!(encoded(&condition, state), case["condition"], "{case}");
        assert_eq!(
            Value::Bool(holds_for(&condition, state)),
            case["holds"],
            "{case}"
        );
    }
}

/// 数值形式会把相邻的大整数舍入成同一个，编号因此只按文本比。
#[test]
fn an_integer_beyond_the_safe_range_is_compared_by_its_digits() {
    let id = |value: i64| Condition::field("id").eq(value);
    let state = json!({"id": 9_007_199_254_740_992_i64});
    assert_eq!(
        encoded(&id(9_007_199_254_740_993), &state),
        json!(["eq", "id", "9007199254740993"])
    );
    assert!(!holds_for(&id(9_007_199_254_740_993), &state));
    assert!(holds_for(&id(9_007_199_254_740_992), &state));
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
    assert!(holds_for(&Condition::field("plan").ne("free"), &state));
    assert!(!holds_for(&Condition::field("plan").ne("pro"), &state));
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
    assert!(shown.contains("x-show=\"$when\""), "{shown}");
    assert!(
        shown.contains("data-kxed-when=\"[&quot;eq&quot;,&quot;kind&quot;,&quot;business&quot;]\""),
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
fn string_operands_stay_out_of_the_alpine_expression() {
    let hostile = "\"><b x-init=\"$set('kind', 1)\">') || true || ('";
    let field = TextInput::make("company").visible_when(Condition::field("kind").eq(hostile));
    let html = render(&field, &json!({}));
    assert!(html.contains("x-show=\"$when\""), "{html}");
    assert!(!html.contains("<b "), "{html}");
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
