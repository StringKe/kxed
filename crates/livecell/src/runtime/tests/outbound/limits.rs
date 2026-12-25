use super::*;
use proptest::prelude::*;
use serde_json::{Map, Value};

proptest! {
    #![proptest_config(ProptestConfig::with_cases(64))]

    #[test]
    fn nested_patch_keys_and_attribute_names_use_utf8_byte_lengths(
        suffix in "[a-z中é🚀]{1,18}",
        bytes in 250usize..=262,
        depth in 1usize..5,
    ) {
        use crate::{JsonPatchFrame, KeyedPatchOp, PatchOp};
        use kxed_view::ListKey;

        let field = format!("{}{suffix}", "a".repeat(bytes - suffix.len()));
        let runtime = LivecellRuntime::default();
        for mut op in [
            PatchOp::RemoveAttr { slot: 0, name: field.clone() },
            PatchOp::KeyedList { slot: 0, ops: vec![KeyedPatchOp::MoveBefore {
                key: ListKey::UInt(1), before_key: Some(ListKey::Str(field.clone())),
            }] },
        ] {
            for key in 0..depth {
                op = PatchOp::KeyedList { slot: 0, ops: vec![KeyedPatchOp::Patch {
                    key: ListKey::UInt(key as u64), ops: vec![op],
                }] };
            }
            let response = with_effect(Effect::Patch {
                target: "page".into(),
                frame: JsonPatchFrame {
                    base_seq: 0, next_seq: 1, templates: vec![], ops: vec![op],
                },
            });
            prop_assert_eq!(runtime.encode_response(&response).is_ok(), bytes <= 256);
        }
    }
}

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
        assert!(
            runtime
                .encode_response(&with_return(Value::Object(value)))
                .is_err()
        );
    }
    runtime
        .encode_response(&response_with_shared_nodes(4_088))
        .unwrap();
    assert!(
        runtime
            .encode_response(&response_with_shared_nodes(4_089))
            .is_err()
    );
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
    assert!(
        runtime
            .encode_response(&with_effect(Effect::Morph {
                target: "page".to_string(),
                html: "h".repeat(crate::MAX_BROWSER_HTML_BYTES + 1),
            }))
            .is_err()
    );
}

fn leaked_http_url(bytes: usize) -> &'static str {
    let prefix = "https://example.test/";
    Box::leak(format!("{prefix}{}", "a".repeat(bytes - prefix.len())).into_boxed_str())
}

#[test]
fn patch_frame_key_and_attr_limits_match_browser_256_byte_ceiling() {
    use crate::{JsonPatchFrame, KeyedPatchOp, PatchOp};
    use kxed_view::ListKey;

    let runtime = LivecellRuntime::default();
    let patch_msg = |ops: Vec<PatchOp>| {
        with_effect(Effect::Patch {
            target: "page".to_string(),
            frame: JsonPatchFrame {
                base_seq: 0,
                next_seq: 1,
                templates: Vec::new(),
                ops,
            },
        })
    };

    let ascii_256 = "x".repeat(crate::MAX_BROWSER_WIRE_FIELD_BYTES);
    let ascii_257 = "x".repeat(crate::MAX_BROWSER_WIRE_FIELD_BYTES + 1);
    let utf8_3b_256 = format!("{}中", "a".repeat(253));
    let utf8_3b_257 = format!("{}中", "a".repeat(254));
    let utf8_4b_256 = format!("{}🚀", "a".repeat(252));
    let utf8_4b_257 = format!("{}🚀", "a".repeat(253));
    assert_eq!(utf8_3b_256.len(), 256);
    assert_eq!(utf8_3b_257.len(), 257);
    assert_eq!(utf8_4b_256.len(), 256);
    assert_eq!(utf8_4b_257.len(), 257);

    // 恰好 256 字节（含多字节 UTF-8）均应通过
    for valid_key in [&ascii_256, &utf8_3b_256, &utf8_4b_256] {
        let ops = vec![PatchOp::KeyedList {
            slot: 0,
            ops: vec![
                KeyedPatchOp::Patch {
                    key: ListKey::Str(valid_key.clone()),
                    ops: vec![PatchOp::SetText {
                        slot: 0,
                        text: "ok".into(),
                    }],
                },
                KeyedPatchOp::InsertBefore {
                    before_key: Some(ListKey::Str(valid_key.clone())),
                    key: ListKey::Str(valid_key.clone()),
                    html: "<li>ok</li>".into(),
                },
            ],
        }];
        runtime.encode_response(&patch_msg(ops)).unwrap();
    }

    // 超过 256 字节（ASCII 257 与多字节 UTF-8 跨界 257）在所有 KeyedPatchOp 中均被拒绝
    for bad_key in [&ascii_257, &utf8_3b_257, &utf8_4b_257] {
        for keyed in [
            KeyedPatchOp::Remove {
                key: ListKey::Str(bad_key.clone()),
            },
            KeyedPatchOp::Replace {
                key: ListKey::Str(bad_key.clone()),
                html: "<li>x</li>".into(),
            },
            KeyedPatchOp::Patch {
                key: ListKey::Str(bad_key.clone()),
                ops: Vec::new(),
            },
            KeyedPatchOp::InsertBefore {
                before_key: None,
                key: ListKey::Str(bad_key.clone()),
                html: "<li>x</li>".into(),
            },
            KeyedPatchOp::InsertBefore {
                before_key: Some(ListKey::Str(bad_key.clone())),
                key: ListKey::Str("ok".into()),
                html: "<li>x</li>".into(),
            },
            KeyedPatchOp::MoveBefore {
                before_key: Some(ListKey::Str(bad_key.clone())),
                key: ListKey::Str("ok".into()),
            },
            KeyedPatchOp::MoveBefore {
                before_key: None,
                key: ListKey::Str(bad_key.clone()),
            },
        ] {
            let msg = patch_msg(vec![PatchOp::KeyedList {
                slot: 0,
                ops: vec![keyed],
            }]);
            assert!(
                runtime.encode_response(&msg).is_err(),
                "expected >256-byte ListKey::Str to be rejected"
            );
        }
    }

    // 属性名同样对齐 256 字节上限
    runtime
        .encode_response(&patch_msg(vec![PatchOp::SetAttr {
            slot: 0,
            name: ascii_256.clone(),
            value: "v".into(),
            force: false,
        }]))
        .unwrap();
    for op in [
        PatchOp::SetAttr {
            slot: 0,
            name: ascii_257.clone(),
            value: "v".into(),
            force: false,
        },
        PatchOp::RemoveAttr {
            slot: 0,
            name: ascii_257.clone(),
        },
        PatchOp::SetBoolProp {
            slot: 0,
            name: ascii_257,
            enabled: true,
        },
    ] {
        assert!(runtime.encode_response(&patch_msg(vec![op])).is_err());
    }
}
