use super::*;
use crate::sdui::{RenderOperation, SchemaComponentExt, Viewer, strip_kx_anchors};
use serde_json::json;
use std::collections::BTreeMap;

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
        .preserve_unknown_keys();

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
