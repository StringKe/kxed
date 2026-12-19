use super::Repeater;
use crate::sdui::schema::{ClosureCtx, Dehydrator, Validator};
use crate::sdui::{RenderOperation, Schema, Select, SelectOption, Viewer};
use serde_json::{json, Value};
use std::collections::BTreeMap;

fn currencies(ctx: &ClosureCtx<'_>) -> Vec<SelectOption> {
    let codes: &[&str] = match ctx.get("target_ref").and_then(Value::as_str) {
        Some("site_a") => &["INR", "USD"],
        Some("site_b") => &["PKR"],
        _ => &[],
    };
    codes
        .iter()
        .map(|code| SelectOption::new(*code, *code))
        .collect()
}

fn bindings(multiple: bool, clear: bool) -> Schema {
    let currency = Select::make("currency")
        .required()
        .multiple_if(multiple)
        .options_with(currencies);
    let currency = if clear {
        currency.clear_when_not_in_options()
    } else {
        currency
    };
    Schema::new().component(
        Repeater::make("bindings").schema(
            Schema::new()
                .component(
                    Select::make("target_ref")
                        .options([
                            SelectOption::new("site_a", "Site A"),
                            SelectOption::new("site_b", "Site B"),
                        ])
                        .live(),
                )
                .component(currency),
        ),
    )
}

fn render(schema: &Schema, state: &Value) -> String {
    let errors = BTreeMap::new();
    let viewer = Viewer::anonymous();
    let ctx = ClosureCtx::for_render(&errors, state, &viewer, RenderOperation::Direct, false);
    schema.render_to_string(&ctx)
}

#[test]
fn switching_the_upstream_site_drops_a_single_currency_that_is_no_longer_offered() {
    let schema = bindings(false, true);
    let switched = json!({"bindings": [
        {"target_ref": "site_b", "currency": "INR"},
        {"target_ref": "site_a", "currency": "USD"},
    ]});

    let html = render(&schema, &switched);
    assert!(html.contains(r#"name="bindings.0.currency" value="""#));
    assert!(html.contains(r#"name="bindings.1.currency" value="USD""#));

    let submitted = Dehydrator::from_schema(schema.clone()).apply(&switched);
    assert_eq!(submitted["bindings"][0]["currency"], json!(""));
    assert_eq!(submitted["bindings"][1]["currency"], json!("USD"));

    let errors = Validator::from_schema(schema).run(&switched);
    assert!(errors.contains_key("bindings.0.currency"), "{errors:?}");
    assert!(!errors.contains_key("bindings.1.currency"), "{errors:?}");
}

#[test]
fn switching_the_upstream_site_keeps_only_offered_items_of_a_multiple_select() {
    let schema = bindings(true, true);
    let switched = json!({"bindings": [
        {"target_ref": "site_b", "currency": ["INR", "PKR"]},
        {"target_ref": "site_a", "currency": ["INR", "USD"]},
    ]});

    let submitted = Dehydrator::from_schema(schema.clone()).apply(&switched);
    assert_eq!(submitted["bindings"][0]["currency"], json!(["PKR"]));
    assert_eq!(submitted["bindings"][1]["currency"], json!(["INR", "USD"]));

    let emptied = json!({"bindings": [{"target_ref": "site_b", "currency": ["INR"]}]});
    let submitted = Dehydrator::from_schema(schema.clone()).apply(&emptied);
    assert_eq!(submitted["bindings"][0]["currency"], json!([]));
    let errors = Validator::from_schema(schema.clone()).run(&emptied);
    assert!(errors.contains_key("bindings.0.currency"), "{errors:?}");
    assert!(!render(&schema, &emptied).contains(r#"value="INR""#));
}

#[test]
fn values_refilled_on_the_edit_page_survive_when_they_are_still_offered() {
    for multiple in [false, true] {
        let schema = bindings(multiple, true);
        let currency = if multiple {
            json!(["INR", "USD"])
        } else {
            json!("INR")
        };
        let record = json!({"bindings": [{"target_ref": "site_a", "currency": currency}]});

        assert!(render(&schema, &record).contains(r#"name="bindings.0.currency" value="INR"#));
        let submitted = Dehydrator::from_schema(schema.clone()).apply(&record);
        assert_eq!(submitted["bindings"][0]["currency"], currency);
        assert!(Validator::from_schema(schema).run(&record).is_empty());
    }
}

#[test]
fn without_the_switch_a_stale_value_is_kept_as_before() {
    for multiple in [false, true] {
        let schema = bindings(multiple, false);
        let currency = if multiple {
            json!(["INR"])
        } else {
            json!("INR")
        };
        let switched = json!({"bindings": [{"target_ref": "site_b", "currency": currency}]});

        assert!(render(&schema, &switched).contains(r#"name="bindings.0.currency" value="INR"#));
        let submitted = Dehydrator::from_schema(schema).apply(&switched);
        assert_eq!(submitted["bindings"][0]["currency"], currency);
    }
}
