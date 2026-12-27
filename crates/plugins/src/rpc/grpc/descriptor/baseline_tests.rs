use super::baseline::{FieldNumbersBaseline, apply_baseline};
use super::{PACKAGE, proto_text, types};
use prost::Message;
use prost_reflect::{DescriptorPool, DynamicMessage, SerializeOptions};
use prost_types::{FileDescriptorProto, FileDescriptorSet};
use serde_json::{Value, json};
use std::collections::BTreeMap;

fn build_file(
    schema_fn: fn() -> Value,
    baseline: Option<&FieldNumbersBaseline>,
) -> Result<(FileDescriptorProto, FieldNumbersBaseline), String> {
    let mut messages = Vec::new();
    let mut omittable_repeated = BTreeMap::new();
    types::message_for(
        "CardInput",
        schema_fn,
        &mut messages,
        &mut omittable_repeated,
    )?;
    let mut file = FileDescriptorProto {
        name: Some("kxed/rpc.proto".to_owned()),
        package: Some(PACKAGE.to_owned()),
        message_type: messages,
        syntax: Some("proto3".to_owned()),
        ..FileDescriptorProto::default()
    };
    apply_baseline(&mut file, baseline)?;
    let exported = FieldNumbersBaseline::from_file(&file, baseline)?;
    Ok((file, exported))
}

fn pool_for(file: &FileDescriptorProto) -> DescriptorPool {
    DescriptorPool::from_file_descriptor_set(FileDescriptorSet {
        file: vec![file.clone()],
    })
    .expect("valid descriptor pool")
}

fn encode_json(file: &FileDescriptorProto, msg_name: &str, value: Value) -> Vec<u8> {
    let pool = pool_for(file);
    let desc = pool.get_message_by_name(msg_name).unwrap();
    let msg = DynamicMessage::deserialize(desc, value).unwrap();
    msg.encode_to_vec()
}

fn decode_json(file: &FileDescriptorProto, msg_name: &str, bytes: &[u8]) -> Value {
    let pool = pool_for(file);
    let desc = pool.get_message_by_name(msg_name).unwrap();
    let msg = DynamicMessage::decode(desc, bytes).unwrap();
    let opts = SerializeOptions::new()
        .skip_default_fields(false)
        .use_proto_field_name(true);
    msg.serialize_with_options(serde_json::value::Serializer, &opts)
        .unwrap()
}

fn card_v1() -> Value {
    json!({
        "components": {
            "Card": {
                "type": "object",
                "properties": {
                    "city": { "type": ["string", "null"] },
                    "title": { "type": ["string", "null"] }
                }
            }
        },
        "schema": { "$ref": "#/components/schemas/Card" }
    })
}

fn card_v2_prepend_alias() -> Value {
    json!({
        "components": {
            "Card": {
                "type": "object",
                "properties": {
                    "alias": { "type": ["string", "null"] },
                    "city": { "type": ["string", "null"] },
                    "title": { "type": ["string", "null"] }
                }
            }
        },
        "schema": { "$ref": "#/components/schemas/Card" }
    })
}

fn card_v2_append_zone() -> Value {
    json!({
        "components": {
            "Card": {
                "type": "object",
                "properties": {
                    "city": { "type": ["string", "null"] },
                    "title": { "type": ["string", "null"] },
                    "zone": { "type": ["string", "null"] }
                }
            }
        },
        "schema": { "$ref": "#/components/schemas/Card" }
    })
}

fn card_v3_delete_city_add_alias() -> Value {
    json!({
        "components": {
            "Card": {
                "type": "object",
                "properties": {
                    "alias": { "type": ["string", "null"] },
                    "title": { "type": ["string", "null"] }
                }
            }
        },
        "schema": { "$ref": "#/components/schemas/Card" }
    })
}

fn card_v4_delete_title_readd_city_and_badge() -> Value {
    json!({
        "components": {
            "Card": {
                "type": "object",
                "properties": {
                    "alias": { "type": ["string", "null"] },
                    "badge": { "type": ["string", "null"] },
                    "city": { "type": ["string", "null"] }
                }
            }
        },
        "schema": { "$ref": "#/components/schemas/Card" }
    })
}

fn card_incompatible_type() -> Value {
    json!({
        "components": {
            "Card": {
                "type": "object",
                "properties": {
                    "city": { "type": ["integer", "null"] },
                    "title": { "type": ["string", "null"] }
                }
            }
        },
        "schema": { "$ref": "#/components/schemas/Card" }
    })
}

fn card_incompatible_repeated() -> Value {
    json!({
        "components": {
            "Card": {
                "type": "object",
                "properties": {
                    "city": { "type": "array", "items": { "type": "string" } },
                    "title": { "type": ["string", "null"] }
                }
            }
        },
        "schema": { "$ref": "#/components/schemas/Card" }
    })
}

#[test]
fn adding_lexicographically_earlier_and_later_same_type_fields_preserves_bidirectional_wire() {
    let (v1_file, b1) = build_file(card_v1, None).unwrap();
    assert_eq!(b1.messages["Card"].fields["city"].number, 1);
    assert_eq!(b1.messages["Card"].fields["title"].number, 2);

    let b1_roundtrip = FieldNumbersBaseline::parse(&b1.to_pretty_json().unwrap()).unwrap();
    assert_eq!(b1_roundtrip, b1);

    let (v2_alias, b2_alias) = build_file(card_v2_prepend_alias, Some(&b1_roundtrip)).unwrap();
    assert_eq!(b2_alias.messages["Card"].fields["city"].number, 1);
    assert_eq!(b2_alias.messages["Card"].fields["title"].number, 2);
    assert_eq!(b2_alias.messages["Card"].fields["alias"].number, 3);

    // 旧 -> 新：v1 编码的字节被 v2 解码，city 与 title 不错位，alias 为空。
    let old_bytes = encode_json(
        &v1_file,
        "kxed.rpc.Card",
        json!({ "city": "Dubai", "title": "Editor" }),
    );
    let decoded_by_new = decode_json(&v2_alias, "kxed.rpc.Card", &old_bytes);
    assert_eq!(decoded_by_new["city"], "Dubai");
    assert_eq!(decoded_by_new["title"], "Editor");
    assert!(decoded_by_new.get("alias").is_none());

    // 新 -> 旧：v2 编码带 alias 的字节被 v1 解码，city 与 title 完整保留。
    let new_bytes = encode_json(
        &v2_alias,
        "kxed.rpc.Card",
        json!({ "alias": "DXB", "city": "Dubai", "title": "Editor" }),
    );
    let decoded_by_old = decode_json(&v1_file, "kxed.rpc.Card", &new_bytes);
    assert_eq!(decoded_by_old["city"], "Dubai");
    assert_eq!(decoded_by_old["title"], "Editor");

    // 字典序后新增 zone 同样保持 1、2 不变并双向兼容。
    let (v2_zone, b2_zone) = build_file(card_v2_append_zone, Some(&b1_roundtrip)).unwrap();
    assert_eq!(b2_zone.messages["Card"].fields["city"].number, 1);
    assert_eq!(b2_zone.messages["Card"].fields["title"].number, 2);
    assert_eq!(b2_zone.messages["Card"].fields["zone"].number, 3);
    let decoded_zone = decode_json(&v2_zone, "kxed.rpc.Card", &old_bytes);
    assert_eq!(decoded_zone["city"], "Dubai");
    assert_eq!(decoded_zone["title"], "Editor");
    assert!(decoded_zone.get("zone").is_none());
}

#[test]
fn deleted_field_numbers_enter_reserved_and_are_never_reused() {
    let (_, b1) = build_file(card_v1, None).unwrap();
    let (v3_file, b3) = build_file(card_v3_delete_city_add_alias, Some(&b1)).unwrap();
    assert_eq!(b3.messages["Card"].fields["title"].number, 2);
    assert_eq!(b3.messages["Card"].fields["alias"].number, 3);
    assert!(b3.messages["Card"].reserved.contains(&1));
    assert!(proto_text(&v3_file).contains("reserved 1;"));

    let (v4_file, b4) = build_file(card_v4_delete_title_readd_city_and_badge, Some(&b3)).unwrap();
    assert_eq!(b4.messages["Card"].fields["alias"].number, 3);
    assert_eq!(b4.messages["Card"].fields["badge"].number, 4);
    assert_eq!(b4.messages["Card"].fields["city"].number, 5);
    assert!(b4.messages["Card"].reserved.contains(&1));
    assert!(b4.messages["Card"].reserved.contains(&2));
    assert!(proto_text(&v4_file).contains("reserved 1 to 2;"));
}

#[test]
fn incompatible_type_or_corrupt_baseline_is_rejected() {
    let (_, b1) = build_file(card_v1, None).unwrap();
    let err = build_file(card_incompatible_type, Some(&b1)).unwrap_err();
    assert!(err.contains("Card.city"), "{err}");

    let err = build_file(card_incompatible_repeated, Some(&b1)).unwrap_err();
    assert!(err.contains("Card.city"), "{err}");

    let dup = json!({
        "version": 1,
        "messages": {
            "Card": {
                "fields": {
                    "city": { "number": 1, "type": "string" },
                    "title": { "number": 1, "type": "string" }
                }
            }
        }
    })
    .to_string();
    assert!(
        FieldNumbersBaseline::parse(&dup)
            .unwrap_err()
            .contains("duplicate")
    );

    let reused = json!({
        "version": 1,
        "messages": {
            "Card": {
                "fields": { "city": { "number": 1, "type": "string" } },
                "reserved": [1]
            }
        }
    })
    .to_string();
    assert!(
        FieldNumbersBaseline::parse(&reused)
            .unwrap_err()
            .contains("reserved")
    );

    let bad_range = json!({
        "version": 1,
        "messages": {
            "Card": {
                "fields": { "city": { "number": 19000, "type": "string" } }
            }
        }
    })
    .to_string();
    assert!(FieldNumbersBaseline::parse(&bad_range).is_err());
}
