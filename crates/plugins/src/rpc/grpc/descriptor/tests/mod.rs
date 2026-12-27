mod baseline_prop;

use super::*;
use prost_reflect::DescriptorPool;
use serde_json::json;

#[test]
fn all_of_and_proto3_optional_match_between_descriptor_and_proto_text() {
    fn source() -> serde_json::Value {
        json!({
            "components": {
                "Payload": {
                    "type": "object",
                    "required": ["count", "tags"],
                    "properties": {
                        "count": { "type": "integer" },
                        "limit": { "type": "integer" },
                        "note": { "type": ["string", "null"] },
                        "opt_tags": { "type": ["array", "null"], "items": { "type": "string" } },
                        "tags": { "type": "array", "items": { "type": "string" } }
                    }
                }
            },
            "schema": {
                "allOf": [
                    {
                        "type": "object",
                        "properties": { "id": { "type": "integer" } },
                        "required": ["id"]
                    },
                    { "$ref": "#/components/schemas/Payload" }
                ]
            }
        })
    }
    let mut messages = Vec::new();
    let mut omittable_repeated = BTreeMap::new();
    let (root, wrapped) = types::message_for(
        "UpdateInput",
        source,
        &mut messages,
        &mut omittable_repeated,
    )
    .unwrap();
    assert_eq!(root, ".kxed.rpc.UpdateInput");
    assert!(!wrapped);
    assert!(omittable_repeated["kxed.rpc.UpdateInput"].contains("opt_tags"));
    assert!(!omittable_repeated["kxed.rpc.UpdateInput"].contains("tags"));

    let file = FileDescriptorProto {
        name: Some("kxed/rpc.proto".to_owned()),
        package: Some(PACKAGE.to_owned()),
        message_type: messages,
        syntax: Some("proto3".to_owned()),
        ..FileDescriptorProto::default()
    };
    let pool = DescriptorPool::from_file_descriptor_set(prost_types::FileDescriptorSet {
        file: vec![file.clone()],
    })
    .expect("valid proto3 descriptor pool");
    let desc = pool.get_message_by_name("kxed.rpc.UpdateInput").unwrap();
    assert!(desc.get_field_by_name("id").unwrap().supports_presence());
    assert!(!desc.get_field_by_name("count").unwrap().supports_presence());
    assert!(desc.get_field_by_name("limit").unwrap().supports_presence());
    assert!(desc.get_field_by_name("note").unwrap().supports_presence());
    assert!(!desc.get_field_by_name("tags").unwrap().supports_presence());

    let text = proto_text(&file);
    assert!(text.contains("optional int64 id = "), "{text}");
    assert!(text.contains("int64 count = "), "{text}");
    assert!(text.contains("optional int64 limit = "), "{text}");
    assert!(text.contains("optional string note = "), "{text}");
    assert!(text.contains("repeated string opt_tags = "), "{text}");
    assert!(text.contains("repeated string tags = "), "{text}");
}

#[test]
fn optional_scalars_round_trip_through_the_generated_message() {
    use prost::Message;
    use prost_reflect::DynamicMessage;

    #[derive(Clone, PartialEq, Message)]
    struct Client {
        #[prost(int64, tag = "1")]
        count: i64,
        #[prost(bool, optional, tag = "2")]
        enabled: Option<bool>,
        #[prost(int64, optional, tag = "3")]
        offset: Option<i64>,
        #[prost(string, optional, tag = "4")]
        title: Option<String>,
    }

    fn source() -> serde_json::Value {
        serde_json::json!({
            "components": {},
            "schema": {
                "type": "object",
                "required": ["count"],
                "properties": {
                    "count": {"type":"integer"},
                    "enabled": {"type":"boolean"},
                    "offset": {"type":"integer"},
                    "title": {"type":"string"}
                }
            }
        })
    }

    let mut messages = Vec::new();
    super::types::message_for("Input", source, &mut messages, &mut Default::default()).unwrap();
    let file = prost_types::FileDescriptorProto {
        name: Some("kxed/rpc.proto".into()),
        syntax: Some("proto3".into()),
        package: Some(super::PACKAGE.into()),
        message_type: messages,
        ..Default::default()
    };
    let pool =
        prost_reflect::DescriptorPool::from_file_descriptor_set(prost_types::FileDescriptorSet {
            file: vec![file],
        })
        .unwrap();
    let desc = pool.get_message_by_name("kxed.rpc.Input").unwrap();
    for (tag, name) in [(1, "count"), (2, "enabled"), (3, "offset"), (4, "title")] {
        assert_eq!(desc.get_field(tag).unwrap().name(), name);
    }
    for count in [0, (1_i64 << 53) + 1] {
        for enabled in [None, Some(false), Some(true)] {
            for offset in [None, Some(0), Some(i64::MIN), Some(i64::MAX)] {
                for title in [None, Some(""), Some("订单")] {
                    let client = Client {
                        count,
                        enabled,
                        offset,
                        title: title.map(String::from),
                    };
                    let encoded = client.encode_to_vec();
                    let decoded = DynamicMessage::decode(desc.clone(), encoded.as_slice()).unwrap();
                    let returned = Client::decode(decoded.encode_to_vec().as_slice()).unwrap();
                    assert_eq!(returned, client);
                }
            }
        }
    }
}
