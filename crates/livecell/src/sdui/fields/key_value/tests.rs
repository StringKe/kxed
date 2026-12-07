use super::{KeyValue, KeyValueEntry};
use crate::sdui::schema::ClosureCtx;
use crate::sdui::{RenderOperation, Viewer};
use serde_json::json;
use std::collections::BTreeMap;

fn headers() -> KeyValue {
    KeyValue::make("headers").entries([
        KeyValueEntry::new("accept", "application/json"),
        KeyValueEntry::new("cache", "no-store"),
    ])
}

#[test]
fn column_headings_keep_a_third_cell_so_the_action_column_lines_up() {
    let html = headers().key_label("Header").render().into_string();
    assert!(html.contains("class=\"kxed-key-value-head\""), "{html}");
    assert!(
        html.contains("class=\"kxed-key-value-heading\">Header<"),
        "{html}"
    );
    assert_eq!(html.matches("kxed-key-value-heading").count(), 3, "{html}");

    let bare = headers().render().into_string();
    assert!(!bare.contains("kxed-key-value-head"), "{bare}");
}

#[test]
fn locked_keys_stay_readonly_while_values_keep_taking_input() {
    let html = headers()
        .without_key_editing()
        .live()
        .render()
        .into_string();
    // 两行各锁一个键输入框，值输入框不带 readonly。
    assert_eq!(html.matches(" readonly").count(), 2, "{html}");
    assert!(
        html.contains("data-livecell-model=\"field:headers.0.value\""),
        "{html}"
    );

    let open = headers().live().render().into_string();
    assert!(!open.contains(" readonly"), "{open}");
}

#[test]
fn reordering_targets_the_owning_array_and_stops_at_the_edges() {
    let html = headers().reorderable().render().into_string();
    assert_eq!(html.matches("aria-label=\"Move up\"").count(), 1, "{html}");
    assert_eq!(
        html.matches("aria-label=\"Move down\"").count(),
        1,
        "{html}"
    );
    assert!(
        html.contains(
            "data-livecell-params=\"[&quot;headers&quot;,0,1,{&quot;id&quot;:&quot;1&quot;}]\""
        ),
        "{html}"
    );
    assert!(
        html.contains("data-livecell-click=\"$field.reorder\""),
        "{html}"
    );

    let fixed = headers().render().into_string();
    assert!(!fixed.contains("aria-label=\"Move up\""), "{fixed}");
}

#[test]
fn row_buttons_share_one_actions_cell_whatever_the_row_position() {
    let html = headers().reorderable().render().into_string();
    assert_eq!(
        html.matches("class=\"kxed-key-value-actions\"").count(),
        2,
        "{html}"
    );
    for row in html.split("class=\"kxed-key-value-row\"").skip(1) {
        let actions = row.find("kxed-key-value-actions").expect("actions cell");
        let delete = row.find("aria-label=\"Remove entry\"").expect("delete");
        assert!(actions < delete, "{row}");
    }
}

#[test]
fn add_action_label_writes_the_same_slot_as_add_label() {
    let html = headers()
        .add_action_label("New header")
        .render()
        .into_string();
    assert!(html.contains("New header"), "{html}");
}

/// 嵌在 Repeater 条目里时集合目标带外层条目的身份段，行按钮首参要与 `store::item_path` 逐字相同。
#[test]
fn a_large_nested_key_value_names_every_row_button_after_the_identity_target() {
    let headers: Vec<_> = (0..500)
        .map(|n| json!({"key": format!("k{n}"), "value": format!("v{n}")}))
        .collect();
    let state = json!({"members": [{"id": "a", "headers": []}, {"id": "b", "headers": headers}]});
    let errors = BTreeMap::new();
    let viewer = Viewer::anonymous();
    let ctx = ClosureCtx::for_render(&errors, &state, &viewer, RenderOperation::Direct, false);
    let html = crate::sdui::Repeater::make("members")
        .schema(crate::sdui::Schema::new().component(KeyValue::make("headers").reorderable()))
        .render_with_context(&ctx)
        .into_string();
    let target = crate::sdui::store::item_path(&state, "members.1.headers");
    assert_ne!(target, "members.1.headers");
    assert_eq!(html.matches("aria-label=\"Remove entry\"").count(), 500);
    for index in [0, 1, 250, 499] {
        let params = format!("data-livecell-params=\"[&quot;{target}&quot;,{index},");
        assert!(
            html.contains(&params),
            "row {index} under {target} in {} bytes",
            html.len()
        );
    }
}

#[test]
fn row_inputs_bind_the_identity_paths_item_path_gives() {
    let state = json!({"headers": [
        {"id": "a", "key": "accept", "value": "application/json"},
        {"id": "b", "key": "cache", "value": "no-store"},
    ]});
    let errors = BTreeMap::new();
    let viewer = Viewer::anonymous();
    let ctx = ClosureCtx::for_render(&errors, &state, &viewer, RenderOperation::Direct, false);
    let html = headers().live().render_with_context(&ctx).into_string();
    for (index, part) in [(0, "key"), (0, "value"), (1, "key"), (1, "value")] {
        let expected = crate::sdui::store::item_path(&state, &format!("headers.{index}.{part}"));
        assert_ne!(expected, format!("headers.{index}.{part}"));
        let model = format!("data-livecell-model=\"field:{expected}\"");
        assert!(html.contains(&model), "{model} in {html}");
    }
}

#[test]
fn key_value_row_inputs_have_accessible_names_without_lint_warnings() {
    let html = headers().render().into_string();
    assert!(html.contains("aria-label=\"Key\""), "{html}");
    assert!(html.contains("aria-label=\"Value\""), "{html}");
    let unlabeled: Vec<_> = crate::lint::page_warnings(&html)
        .into_iter()
        .filter(|w| w.rule == crate::lint::PageRule::UnlabeledControl)
        .collect();
    assert!(unlabeled.is_empty(), "{unlabeled:?}");
}

#[test]
fn currency_money_renders_select_and_decimal_inputs_and_round_trips_json_object() {
    use crate::sdui::{Currency, Dehydrator, Schema, Validator};

    let field = KeyValue::make("limits").currency_money([
        Currency::custom("USD").unwrap(),
        Currency::custom("JPY").unwrap(),
    ]);
    let state = json!({"limits": {"USD": 1250, "JPY": 500}});
    let errors = BTreeMap::new();
    let viewer = Viewer::anonymous();
    let ctx = ClosureCtx::for_render(&errors, &state, &viewer, RenderOperation::Direct, false);
    let html = field.render_with_context(&ctx).into_string();

    assert!(html.contains("<select"), "{html}");
    assert!(html.contains("selected value=\"USD\""), "{html}");
    assert!(html.contains("selected value=\"JPY\""), "{html}");
    assert!(html.contains("value=\"12.50\""), "{html}");
    assert!(html.contains("value=\"500\""), "{html}");
    assert!(html.contains("inputmode=\"decimal\""), "{html}");
    assert!(html.contains("font-variant-numeric:tabular-nums"), "{html}");

    let schema = Schema::new().component(field);
    let validator = Validator::from_schema(schema.clone());
    let valid_payload = json!({
        "limits": [
            {"key": "USD", "value": "19.95"},
            {"key": "JPY", "value": "800"}
        ]
    });
    assert!(validator.run(&valid_payload).is_empty());

    let dehydrated = Dehydrator::from_schema(schema).apply(&valid_payload);
    assert_eq!(dehydrated, json!({"limits": {"USD": 1995, "JPY": 800}}));

    let bad_scale = json!({"limits": [{"key": "JPY", "value": "10.5"}]});
    assert!(validator.run(&bad_scale).contains_key("limits"));

    let duplicate = json!({
        "limits": [
            {"key": "USD", "value": "1.00"},
            {"key": "USD", "value": "2.00"}
        ]
    });
    assert!(validator.run(&duplicate).contains_key("limits"));

    let unsupported = json!({"limits": [{"key": "EUR", "value": "1.00"}]});
    assert!(validator.run(&unsupported).contains_key("limits"));
}

#[test]
fn json_object_round_trips_plain_strings_without_money_mode() {
    use crate::sdui::{Dehydrator, Schema, SelectOption};

    let field = KeyValue::make("meta")
        .key_options([
            SelectOption::new("region", "Region"),
            SelectOption::new("env", "Env"),
        ])
        .json_object();
    let state = json!({"meta": {"region": "ap-east-1"}});
    let errors = BTreeMap::new();
    let viewer = Viewer::anonymous();
    let ctx = ClosureCtx::for_render(&errors, &state, &viewer, RenderOperation::Direct, false);
    let html = field.render_with_context(&ctx).into_string();
    assert!(html.contains("selected value=\"region\""), "{html}");
    assert!(html.contains("value=\"ap-east-1\""), "{html}");
    assert!(!html.contains("inputmode=\"decimal\""), "{html}");

    let schema = Schema::new().component(field);
    let submitted = json!({
        "meta": [
            {"key": "region", "value": "us-west-2"},
            {"key": "   ", "value": "ignored"}
        ]
    });
    assert_eq!(
        Dehydrator::from_schema(schema).apply(&submitted),
        json!({"meta": {"region": "us-west-2"}})
    );
}
