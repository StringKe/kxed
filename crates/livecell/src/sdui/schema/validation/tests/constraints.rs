//! P1-08：控件约束属性接入 `Validator::from_schema` 与 `data-livecell-rules`，并与显式 `Rule` 与 `Schema::bind` 兼容。

use crate::sdui::schema::validation::{Rule, Validator};
use crate::sdui::{ClosureCtx, DatePicker, NumberInput, Schema, Slider, TextInput};
use serde_json::{Value, json};

fn published_rules(html: &str) -> Vec<Value> {
    let marker = "data-livecell-rules=\"";
    let start = html.find(marker).expect("data-livecell-rules attribute") + marker.len();
    let end = start + html[start..].find('"').expect("closing quote");
    let decoded = html[start..end].replace("&quot;", "\"");
    serde_json::from_str(&decoded).expect("valid JSON rules")
}

#[test]
fn number_input_constraints_run_in_validator_and_client_rules() {
    let schema = Schema::new()
        .component(NumberInput::make("qty").min("1").max("10").integer())
        .component(NumberInput::make("price").min("0").step("0.5"));
    let validator = Validator::from_schema(schema.clone());

    assert!(validator.run(&json!({})).is_empty());
    assert!(
        validator
            .run(&json!({"qty": "1", "price": "0.5"}))
            .is_empty()
    );
    assert!(
        validator
            .run(&json!({"qty": "10", "price": "2.0"}))
            .is_empty()
    );

    let neg = validator.run(&json!({"qty": "-5", "price": "1"}));
    assert!(neg.contains_key("qty"), "{neg:?}");
    let decimal = validator.run(&json!({"qty": "1.5", "price": "1"}));
    assert!(decimal.contains_key("qty"), "{decimal:?}");
    let over = validator.run(&json!({"qty": "11", "price": "1"}));
    assert!(over.contains_key("qty"), "{over:?}");
    let non_num = validator.run(&json!({"qty": "abc", "price": "1"}));
    assert_eq!(non_num["qty"].len(), 1, "{non_num:?}");
    let off_step = validator.run(&json!({"qty": "2", "price": "0.3"}));
    assert!(off_step.contains_key("price"), "{off_step:?}");

    // NumberInput 的可达 clamp 边界（min/max 非步长倍数）同样放行，中间错步仍拦截。
    let clamped = Validator::from_schema(
        Schema::new().component(NumberInput::make("odd").min("1").max("10").step("2")),
    );
    assert!(clamped.run(&json!({"odd": "1"})).is_empty());
    assert!(clamped.run(&json!({"odd": "10"})).is_empty());
    assert!(clamped.run(&json!({"odd": "3"})).contains_key("odd"));

    let qty_html = NumberInput::make("qty")
        .min("1")
        .max("10")
        .integer()
        .render_to_string();
    let rules = published_rules(&qty_html);
    let names: Vec<_> = rules.iter().map(|r| r["rule"].as_str().unwrap()).collect();
    assert!(names.contains(&"integer"), "{rules:?}");
    assert!(names.contains(&"min"), "{rules:?}");
    assert!(names.contains(&"max"), "{rules:?}");
    assert!(!names.contains(&"numeric"), "{rules:?}");
}

#[test]
fn text_input_length_and_value_constraints_run_in_validator_and_client_rules() {
    let schema = Schema::new()
        .component(TextInput::make("code").min_length(3).max_length(5))
        .component(TextInput::make("score").min_value("10").max_value("20"));
    let validator = Validator::from_schema(schema);

    assert!(validator.run(&json!({})).is_empty());
    assert!(
        validator
            .run(&json!({"code": "abc", "score": "15"}))
            .is_empty()
    );
    assert!(
        validator
            .run(&json!({"code": "ab", "score": "15"}))
            .contains_key("code")
    );
    assert!(
        validator
            .run(&json!({"code": "abcdef", "score": "15"}))
            .contains_key("code")
    );
    assert!(
        validator
            .run(&json!({"code": "abc", "score": "5"}))
            .contains_key("score")
    );
    assert!(
        validator
            .run(&json!({"code": "abc", "score": "25"}))
            .contains_key("score")
    );

    let code_rules = published_rules(
        &TextInput::make("code")
            .min_length(3)
            .max_length(5)
            .render_to_string(),
    );
    assert_eq!(code_rules[0]["rule"], json!("min_length"));
    assert_eq!(code_rules[0]["value"], json!(3));
    assert_eq!(code_rules[1]["rule"], json!("max_length"));
    assert_eq!(code_rules[1]["value"], json!(5));
}

#[test]
fn slider_validates_bounds_and_step_relative_to_min() {
    let slider = Slider::make("level").range("1", "10").step("2");
    let html = slider.render_to_string();
    let validator = Validator::from_schema(Schema::new().component(slider));

    assert!(validator.run(&json!({})).is_empty());
    assert!(validator.run(&json!({"level": "1"})).is_empty());
    assert!(validator.run(&json!({"level": "3"})).is_empty());
    assert!(validator.run(&json!({"level": "9"})).is_empty());
    assert!(validator.run(&json!({"level": "10"})).is_empty());

    assert!(validator.run(&json!({"level": "2"})).contains_key("level"));
    assert!(validator.run(&json!({"level": "0"})).contains_key("level"));
    assert!(validator.run(&json!({"level": "11"})).contains_key("level"));
    assert!(
        validator
            .run(&json!({"level": "1.5"}))
            .contains_key("level")
    );

    let rules = published_rules(&html);
    let step = rules
        .iter()
        .find(|entry| entry["rule"] == json!("step"))
        .expect("step rule");
    assert_eq!(
        step["value"],
        json!({"step": 2, "base": 1, "min": 1, "max": 10})
    );
}

#[test]
fn date_picker_constraints_reject_out_of_range_and_disabled_dates() {
    let picker = DatePicker::make("due")
        .min("2025-03-01")
        .max("2025-03-31")
        .disabled_dates(vec!["2025-03-15".to_string()]);
    let html = picker.render_to_string();
    let validator = Validator::from_schema(Schema::new().component(picker));

    assert!(validator.run(&json!({})).is_empty());
    assert!(validator.run(&json!({"due": "2025-03-01"})).is_empty());
    assert!(validator.run(&json!({"due": "2025-03-31"})).is_empty());
    assert!(
        validator
            .run(&json!({"due": "2025-02-28"}))
            .contains_key("due")
    );
    assert!(
        validator
            .run(&json!({"due": "2025-04-01"}))
            .contains_key("due")
    );
    assert!(
        validator
            .run(&json!({"due": "2025-03-15"}))
            .contains_key("due")
    );

    let rules = published_rules(&html);
    assert!(
        rules
            .iter()
            .any(|r| r["rule"] == json!("date_min") && r["value"] == json!("2025-03-01"))
    );
    assert!(
        rules
            .iter()
            .any(|r| r["rule"] == json!("date_max") && r["value"] == json!("2025-03-31"))
    );
    assert!(
        rules
            .iter()
            .any(|r| r["rule"] == json!("disabled_dates") && r["value"] == json!(["2025-03-15"]))
    );
}

#[test]
fn explicit_rules_take_precedence_without_duplicates_and_schema_bind_allows_control_constraints() {
    let custom = NumberInput::make("qty")
        .min("1")
        .max("10")
        .rule(Rule::min_value(1.0).message("At least one"))
        .rule(Rule::between(1.0, 10.0));
    let errors = Validator::from_schema(Schema::new().component(custom)).run(&json!({"qty": "0"}));
    assert_eq!(
        errors["qty"],
        vec!["At least one", "The qty field must be between 1 and 10",]
    );

    // 绑定 procedure 的表单禁止显式 `.rule(..)`，控件约束属性不得触发该禁令。
    let bound = Schema::bind("orders.save")
        .component(NumberInput::make("qty").min("1").max("10").integer())
        .component(Slider::make("priority").range("1", "5").step("1"))
        .component(TextInput::make("note").max_length(20))
        .component(DatePicker::make("due").min("2025-01-01"));
    assert!(!bound.render_to_string(&ClosureCtx::empty()).is_empty());
}
