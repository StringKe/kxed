use super::*;
use serde_json::{Map, Value};

#[test]
fn nested_json_boundaries_match_the_browser_frame_budget() {
    let runtime = LivecellRuntime::default();
    for value in [
        nested_arrays(30),
        Value::Array(vec![Value::Null; crate::MAX_BROWSER_JSON_ARRAY_ITEMS]),
        Value::Object(object_with(crate::MAX_BROWSER_JSON_OBJECT_PROPERTIES)),
        Value::String("x".repeat(crate::MAX_BROWSER_JSON_STRING_BYTES)),
    ] {
        runtime.encode_response(&with_return(value)).unwrap();
    }
    for value in [
        nested_arrays(31),
        Value::Array(vec![Value::Null; crate::MAX_BROWSER_JSON_ARRAY_ITEMS + 1]),
        Value::Object(object_with(crate::MAX_BROWSER_JSON_OBJECT_PROPERTIES + 1)),
        Value::String("x".repeat(crate::MAX_BROWSER_JSON_STRING_BYTES + 1)),
    ] {
        assert!(runtime.encode_response(&with_return(value)).is_err());
    }
    for key in ["__proto__", "constructor", "prototype"] {
        let mut value = Map::new();
        value.insert(key.to_string(), Value::Null);
        assert!(runtime
            .encode_response(&with_return(Value::Object(value)))
            .is_err());
    }
    runtime
        .encode_response(&response_with_shared_nodes(4_088))
        .unwrap();
    assert!(runtime
        .encode_response(&response_with_shared_nodes(4_089))
        .is_err());
}

#[test]
fn typed_string_and_collection_boundaries_are_exact() {
    let runtime = LivecellRuntime::with_limits(LivecellLimits {
        max_response_bytes: crate::MAX_BROWSER_RESPONSE_BYTES,
        ..LivecellLimits::default()
    })
    .unwrap();
    let maximum_url = leaked_http_url(crate::MAX_BROWSER_URL_BYTES);
    let valid = ServerMessage {
        page: "p".repeat(crate::MAX_BROWSER_WIRE_FIELD_BYTES),
        dispatches: vec![Dispatch {
            name: "d".repeat(crate::MAX_BROWSER_WIRE_FIELD_BYTES),
            params: vec![Value::Null; crate::MAX_BROWSER_DISPATCH_PARAMS],
            self_only: false,
        }],
        assets: vec![AssetDescriptor::Style {
            key: "k".repeat(crate::MAX_BROWSER_ASSET_KEY_BYTES),
            source: AssetDescriptorSource::Remote {
                url: maximum_url.into(),
            },
        }],
        effects: vec![
            Effect::Morph {
                target: "t".repeat(crate::MAX_BROWSER_WIRE_FIELD_BYTES),
                html: String::new(),
            },
            Effect::Redirect {
                url: maximum_url.to_string(),
            },
            Effect::Custom {
                kind: "c".repeat(crate::MAX_BROWSER_EFFECT_KIND_BYTES),
                payload: Value::Null,
            },
        ],
        ..response()
    };
    runtime.encode_response(&valid).unwrap();

    let oversized_url = leaked_http_url(crate::MAX_BROWSER_URL_BYTES + 1);
    for candidate in [
        ServerMessage {
            page: "p".repeat(crate::MAX_BROWSER_WIRE_FIELD_BYTES + 1),
            ..response()
        },
        ServerMessage {
            dispatches: vec![Dispatch {
                name: "d".repeat(crate::MAX_BROWSER_WIRE_FIELD_BYTES + 1),
                params: Vec::new(),
                self_only: false,
            }],
            ..response()
        },
        with_asset(AssetDescriptor::Style {
            key: "k".repeat(crate::MAX_BROWSER_ASSET_KEY_BYTES + 1),
            source: AssetDescriptorSource::Remote {
                url: "https://example.test/app.css".into(),
            },
        }),
        with_effect(Effect::Morph {
            target: "t".repeat(crate::MAX_BROWSER_WIRE_FIELD_BYTES + 1),
            html: String::new(),
        }),
        with_effect(Effect::Redirect {
            url: oversized_url.to_string(),
        }),
        with_effect(Effect::Custom {
            kind: "c".repeat(crate::MAX_BROWSER_EFFECT_KIND_BYTES + 1),
            payload: Value::Null,
        }),
    ] {
        assert!(runtime.encode_response(&candidate).is_err());
    }

    runtime
        .encode_response(&with_effect(Effect::Morph {
            target: "page".to_string(),
            html: "h".repeat(crate::MAX_BROWSER_HTML_BYTES),
        }))
        .unwrap();
    assert!(runtime
        .encode_response(&with_effect(Effect::Morph {
            target: "page".to_string(),
            html: "h".repeat(crate::MAX_BROWSER_HTML_BYTES + 1),
        }))
        .is_err());
}

fn leaked_http_url(bytes: usize) -> &'static str {
    let prefix = "https://example.test/";
    Box::leak(format!("{prefix}{}", "a".repeat(bytes - prefix.len())).into_boxed_str())
}
