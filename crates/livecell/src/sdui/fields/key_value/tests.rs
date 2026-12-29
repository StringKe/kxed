use super::{KeyValue, KeyValueEntry};
use crate::sdui::schema::ClosureCtx;
use crate::sdui::{RenderOperation, SchemaComponentExt, Viewer, strip_kx_anchors};
use serde_json::json;
use std::collections::BTreeMap;

fn headers() -> KeyValue {
    KeyValue::make("headers").entries([
        KeyValueEntry::new("accept", "application/json"),
        KeyValueEntry::new("cache", "no-store"),
    ])
}

#[test]
fn the_add_button_takes_the_field_size_and_row_buttons_form_a_group() {
    let html = headers().size(crate::sdui::Size::Md).render_to_string();
    let add = html
        .split("<button")
        .find(|tag| tag.contains("$field.add"))
        .expect("add button");
    assert!(add.contains("data-kxed-size=\"md\""), "{add}");
    let plain = headers().render_to_string();
    let add = plain
        .split("<button")
        .find(|tag| tag.contains("$field.add"))
        .expect("add button");
    assert!(!add.contains("data-kxed-size"), "默认 sm 档不写属性：{add}");
    assert!(
        html.contains("kxed-key-value-actions kxed-button-group"),
        "{html}"
    );
    let remove = |html: &str| {
        html.split("<button")
            .find(|tag| tag.contains("$field.remove"))
            .expect("remove button")
            .to_string()
    };
    assert!(
        remove(&html).contains("data-kxed-size=\"lg\""),
        "图标键比字段高一档"
    );
    assert!(
        remove(&plain).contains("data-kxed-size=\"md\""),
        "默认字段 sm 对应 md"
    );
}

#[test]
fn column_headings_keep_a_third_cell_so_the_action_column_lines_up() {
    let html = strip_kx_anchors(&headers().key_label("Header").render_to_string());
    assert!(html.contains("class=\"kxed-key-value-head\""), "{html}");
    assert!(
        html.contains("class=\"kxed-key-value-heading\">Header</span>"),
        "{html}"
    );
    assert_eq!(html.matches("kxed-key-value-heading").count(), 3, "{html}");

    let bare = headers().render_to_string();
    assert!(!bare.contains("kxed-key-value-head"), "{bare}");

    let empty = KeyValue::make("headers")
        .key_label("Header")
        .render_to_string();
    assert!(
        !empty.contains("kxed-key-value-head"),
        "0 rows should not render orphan table headings: {empty}"
    );
}

#[test]
fn locked_keys_stay_readonly_while_values_keep_taking_input() {
    let html = headers().without_key_editing().live().render_to_string();
    // 两行各锁一个键输入框，值输入框不带 readonly。
    assert_eq!(html.matches(" readonly").count(), 2, "{html}");
    assert!(
        html.contains("data-livecell-model=\"field:headers.0.value\""),
        "{html}"
    );

    let open = headers().live().render_to_string();
    assert!(!open.contains(" readonly"), "{open}");
}

#[test]
fn reordering_targets_the_owning_array_and_stops_at_the_edges() {
    let html = headers().reorderable().render_to_string();
    // 两行各有两个键，首行的上移与末行的下移禁用。
    assert_eq!(html.matches("aria-label=\"Move up\"").count(), 2, "{html}");
    assert_eq!(
        html.matches("aria-label=\"Move down\"").count(),
        2,
        "{html}"
    );
    assert_eq!(html.matches(" disabled").count(), 2, "{html}");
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

    let fixed = headers().render_to_string();
    assert!(!fixed.contains("aria-label=\"Move up\""), "{fixed}");
}

#[test]
fn row_buttons_share_one_actions_cell_whatever_the_row_position() {
    let html = headers().reorderable().render_to_string();
    assert_eq!(
        html.matches("class=\"kxed-key-value-actions kxed-button-group\"")
            .count(),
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
    let html = headers().add_action_label("New header").render_to_string();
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
        .render_schema_to_string(&ctx);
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
    let html = headers().live().render_schema_to_string(&ctx);
    for (index, part) in [(0, "key"), (0, "value"), (1, "key"), (1, "value")] {
        let expected = crate::sdui::store::item_path(&state, &format!("headers.{index}.{part}"));
        assert_ne!(expected, format!("headers.{index}.{part}"));
        let model = format!("data-livecell-model=\"field:{expected}\"");
        assert!(html.contains(&model), "{model} in {html}");
    }
}

#[test]
fn key_value_row_inputs_have_accessible_names_without_lint_warnings() {
    for key in [None, Some("  "), Some("字段名")] {
        for value in [None, Some("\t"), Some("Value label")] {
            let mut field = headers();
            if let Some(label) = key {
                field = field.key_label(label);
            }
            if let Some(label) = value {
                field = field.value_label(label);
            }
            let html = field.render_to_string();
            for (label, fallback) in [(key, "Key"), (value, "Value")] {
                let expected = label.filter(|s| !s.trim().is_empty()).unwrap_or(fallback);
                let aria = format!("aria-label=\"{expected}\"");
                assert_eq!(html.matches(&aria).count(), 2, "{html}");
            }
        }
    }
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
    let html = field.render_schema_to_string(&ctx);

    assert!(html.contains("<select"), "{html}");
    assert!(html.contains("value=\"USD\" selected"), "{html}");
    assert!(html.contains("value=\"JPY\" selected"), "{html}");
    assert!(html.contains("value=\"12.50\""), "{html}");
    assert!(html.contains("value=\"500\""), "{html}");
    assert!(html.contains("inputmode=\"decimal\""), "{html}");
    assert!(
        html.contains("font-variant-numeric:tabular-nums;text-align:end"),
        "{html}"
    );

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
    let html = field.render_schema_to_string(&ctx);
    assert!(html.contains("value=\"region\" selected"), "{html}");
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

#[test]
fn readonly_currency_money_does_not_render_interactive_select() {
    use crate::sdui::Currency;

    let field = KeyValue::make("limits")
        .currency_money([
            Currency::custom("USD").unwrap(),
            Currency::custom("JPY").unwrap(),
        ])
        .readonly();
    let state = json!({"limits": {"USD": 1250}});
    let errors = BTreeMap::new();
    let viewer = Viewer::anonymous();
    let ctx = ClosureCtx::for_render(&errors, &state, &viewer, RenderOperation::Direct, false);
    let html = field.render_schema_to_string(&ctx);

    assert!(!html.contains("<select"), "{html}");
    assert!(html.contains("readonly"), "{html}");
    assert!(html.contains("value=\"USD\""), "{html}");
    assert!(html.contains("value=\"12.50\""), "{html}");
}

#[test]
fn currency_money_skips_blank_amounts_and_trims_currency_keys_in_array_mode() {
    use crate::sdui::{Currency, Dehydrator, Schema, Validator};
    let schema = Schema::new().component(KeyValue::make("limits").currency_money([
        Currency::custom("USD").unwrap(),
        Currency::custom("JPY").unwrap(),
    ]));
    let validator = Validator::from_schema(schema.clone());
    let object = Dehydrator::from_schema(schema);
    let array =
        Dehydrator::from_schema(Schema::new().component(KeyValue::make("limits").value_money()));
    for pad in ["", " ", "\t", "\n"] {
        for (key, input, units, omitted) in [
            ("JPY", "500", 500, "USD"),
            ("USD", "1.25", 125, "JPY"),
            ("JPY", "0", 0, "USD"),
        ] {
            let row = json!({"key":format!("{pad}{key}{pad}"),"value":input});
            for blank in ["", "   ", "\t"] {
                let state = json!({"limits":[row,{"key":omitted,"value":blank}]});
                assert!(validator.run(&state).is_empty(), "{state}");
                assert_eq!(object.apply(&state), json!({"limits":{(key):units}}));
            }
            assert_eq!(
                array.apply(&json!({"limits":[row]})),
                json!({"limits":[{"key":key,"value":units}]})
            );
        }
    }
}

#[test]
fn key_value_validation_errors_use_sdui_i18n_catalog() {
    use crate::sdui::{Currency, Schema, Validator};

    let schema = Schema::new().component(KeyValue::make("limits").currency_money([
        Currency::custom("USD").unwrap(),
        Currency::custom("JPY").unwrap(),
    ]));
    let validator = Validator::from_schema(schema);

    let dup_err = validator.run(&json!({
        "limits": [
            {"key": "USD", "value": "1.00"},
            {"key": " USD ", "value": "2.00"}
        ]
    }));
    let dup_msg = &dup_err.get("limits").expect("duplicate error")[0];
    assert!(!dup_msg.contains("Duplicate key:"), "{dup_msg}");

    let unknown_err = validator.run(&json!({"limits": [{"key": "EUR", "value": "1.00"}]}));
    let unknown_msg = &unknown_err.get("limits").expect("unknown error")[0];
    assert!(!unknown_msg.contains("Unsupported key:"), "{unknown_msg}");
    assert!(unknown_msg.contains("EUR"), "{unknown_msg}");

    let bad_struct = validator.run(&json!({"limits": "not-an-array"}));
    let struct_msg = &bad_struct.get("limits").expect("structure error")[0];
    assert!(!struct_msg.contains("Invalid key-value"), "{struct_msg}");
}

#[test]
fn json_string_hydrates_string_object_and_dehydrates_with_empty_default() {
    use crate::sdui::{Dehydrator, Schema, Validator};

    let field = KeyValue::make("extra").json_string();
    let state = json!({"extra": "{\"timeout_ms\":\"3000\",\"region\":\"ap-east-1\"}"});
    let errors = BTreeMap::new();
    let viewer = Viewer::anonymous();
    let ctx = ClosureCtx::for_render(&errors, &state, &viewer, RenderOperation::Direct, false);
    let html = field.render_schema_to_string(&ctx);
    assert!(html.contains("value=\"timeout_ms\""), "{html}");
    assert!(html.contains("value=\"3000\""), "{html}");
    assert!(html.contains("value=\"region\""), "{html}");
    assert!(html.contains("value=\"ap-east-1\""), "{html}");

    let schema = Schema::new().component(field);
    let validator = Validator::from_schema(schema.clone());
    let dehydrator = Dehydrator::from_schema(schema);

    assert!(validator.run(&state).is_empty());
    let submitted = json!({
        "extra": [
            {"key": "timeout_ms", "value": "5000"},
            {"key": "   ", "value": "ignored"}
        ]
    });
    assert!(validator.run(&submitted).is_empty());
    assert_eq!(
        dehydrator.apply(&submitted),
        json!({"extra": "{\"timeout_ms\":\"5000\"}"})
    );
    assert_eq!(
        dehydrator.apply(&json!({"extra": []})),
        json!({"extra": "{}"})
    );
    assert_eq!(dehydrator.apply(&json!({})), json!({"extra": "{}"}));

    let custom_empty = Dehydrator::from_schema(
        Schema::new().component(KeyValue::make("extra").json_string_empty_default("")),
    );
    assert_eq!(
        custom_empty.apply(&json!({"extra": []})),
        json!({"extra": ""})
    );
    assert_eq!(custom_empty.apply(&json!({})), json!({"extra": ""}));

    assert!(
        validator
            .run(&json!({"extra": "not-json"}))
            .contains_key("extra")
    );
}

#[test]
fn key_options_with_preserve_unknown_keys_keeps_legacy_keys() {
    use crate::sdui::{Dehydrator, Schema, SelectOption, Validator};

    let options = vec![
        SelectOption::new("timeout_ms", "超时时间"),
        SelectOption::new("retry", "重试次数"),
    ];
    let field = KeyValue::make("extra")
        .json_string()
        .key_options(options)
        .preserve_unknown_keys(true);

    let state = json!({"extra": "{\"timeout_ms\":\"3000\",\"legacy_key\":\"old_val\"}"});
    let errors = BTreeMap::new();
    let viewer = Viewer::anonymous();
    let ctx = ClosureCtx::for_render(&errors, &state, &viewer, RenderOperation::Direct, false);
    let html = strip_kx_anchors(&field.render_schema_to_string(&ctx));
    assert!(html.contains(">超时时间</option>"), "{html}");
    assert!(html.contains("value=\"legacy_key\" selected"), "{html}");
    assert!(html.contains("value=\"old_val\""), "{html}");

    let schema = Schema::new().component(field);
    let validator = Validator::from_schema(schema.clone());
    let dehydrator = Dehydrator::from_schema(schema);

    let submitted = json!({
        "extra": [
            {"key": "timeout_ms", "value": "5000"},
            {"key": "legacy_key", "value": "old_val"}
        ]
    });
    assert!(validator.run(&submitted).is_empty());
    let out = dehydrator.apply(&submitted);
    let parsed: serde_json::Value =
        serde_json::from_str(out["extra"].as_str().expect("json string")).unwrap();
    assert_eq!(
        parsed,
        json!({"timeout_ms": "5000", "legacy_key": "old_val"})
    );
}

proptest::proptest! {
    #[test]
    fn key_value_currency_money_validate_dehydrate_echo_round_trip(
        usd_minor in 0i64..=10_000_000,
        jpy_minor in 0i64..=10_000_000,
        bhd_minor in 0i64..=10_000_000,
        pad_left in "[ \t]{0,3}",
        pad_right in "[ \t]{0,3}",
    ) {
        use crate::sdui::{Currency, Dehydrator, Schema, Validator};
        use kxed_utils::money::format_minor_ungrouped_i64;

        let field = KeyValue::make("limits").currency_money([
            Currency::custom("USD").unwrap(),
            Currency::custom("JPY").unwrap(),
            Currency::custom("BHD").unwrap(),
        ]);
        let schema = Schema::new().component(field);
        let validator = Validator::from_schema(schema.clone());
        let dehydrator = Dehydrator::from_schema(schema);

        let usd_text = format_minor_ungrouped_i64(usd_minor, 2);
        let jpy_text = format_minor_ungrouped_i64(jpy_minor, 0);
        let bhd_text = format_minor_ungrouped_i64(bhd_minor, 3);
        let submitted = json!({
            "limits": [
                {"key": format!("{pad_left}USD{pad_right}"), "value": usd_text},
                {"key": format!("{pad_left}JPY{pad_right}"), "value": jpy_text},
                {"key": format!("{pad_left}BHD{pad_right}"), "value": bhd_text},
                {"key": "   ", "value": "999"}
            ]
        });
        proptest::prop_assert!(validator.run(&submitted).is_empty());

        let dehydrated = dehydrator.apply(&submitted);
        let expected = json!({
            "limits": {"USD": usd_minor, "JPY": jpy_minor, "BHD": bhd_minor}
        });
        proptest::prop_assert_eq!(&dehydrated, &expected);

        let errors = BTreeMap::new();
        let viewer = Viewer::anonymous();
        let ctx = ClosureCtx::for_render(&errors, &dehydrated, &viewer, RenderOperation::Direct, false);
        let html = KeyValue::make("limits")
            .currency_money([
                Currency::custom("USD").unwrap(),
                Currency::custom("JPY").unwrap(),
                Currency::custom("BHD").unwrap(),
            ])
            .render_schema_to_string(&ctx);
        let usd_attr = format!("value=\"{usd_text}\"");
        let jpy_attr = format!("value=\"{jpy_text}\"");
        let bhd_attr = format!("value=\"{bhd_text}\"");
        proptest::prop_assert!(html.contains(&usd_attr));
        proptest::prop_assert!(html.contains(&jpy_attr));
        proptest::prop_assert!(html.contains(&bhd_attr));

        let array_schema = Schema::new().component(KeyValue::make("limits").value_money());
        let array_out = Dehydrator::from_schema(array_schema).apply(&json!({
            "limits": [{"key": format!("{pad_left}JPY{pad_right}"), "value": jpy_text}]
        }));
        proptest::prop_assert_eq!(array_out, json!({"limits": [{"key": "JPY", "value": jpy_minor}]}));
    }

    #[test]
    fn key_value_rejects_duplicate_keys_and_illegal_amounts(
        pad_left in "[ \t]{0,3}",
        pad_right in "[ \t]{0,3}",
        bad_frac in 1u8..=99,
        garbage in "[a-zA-Z]{1,6}",
    ) {
        use crate::sdui::{Currency, Schema, Validator};

        let schema = Schema::new().component(KeyValue::make("limits").currency_money([
            Currency::custom("USD").unwrap(),
            Currency::custom("JPY").unwrap(),
        ]));
        let validator = Validator::from_schema(schema);

        let duplicate = json!({
            "limits": [
                {"key": "JPY", "value": "10"},
                {"key": format!("{pad_left}JPY{pad_right}"), "value": "20"}
            ]
        });
        proptest::prop_assert!(validator.run(&duplicate).contains_key("limits"));

        let bad_scale = json!({
            "limits": [{"key": format!("{pad_left}JPY{pad_right}"), "value": format!("10.{bad_frac}")}]
        });
        proptest::prop_assert!(validator.run(&bad_scale).contains_key("limits"));

        let bad_text = json!({
            "limits": [{"key": "USD", "value": garbage}]
        });
        proptest::prop_assert!(validator.run(&bad_text).contains_key("limits"));
    }
}
