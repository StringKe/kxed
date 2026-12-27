//! 由 describe 的 schema 生成 protobuf 描述：一个 package、一个 service，每个对外 procedure 一个 method。
//! method 名由 procedure 名逐段首字母大写得到，稳定且客户端可预测；重名的 procedure 在启动期报错。

pub(crate) mod baseline;
#[cfg(test)]
mod baseline_tests;
mod types;

use self::baseline::{FieldNumbersBaseline, apply_baseline};
use kxed_runtime::procedure::public_list;
use prost_types::{
    DescriptorProto, FieldDescriptorProto, FileDescriptorProto, MethodDescriptorProto,
    ServiceDescriptorProto,
};
use std::collections::{BTreeMap, BTreeSet};

pub const PACKAGE: &str = "kxed.rpc";
pub const SERVICE: &str = "Kxed";

/// 生成结果：文件描述、每个 method 两侧是否包了 `value` 字段、可省略 repeated 字段表及规范化基线 JSON。
pub(crate) struct Generated {
    pub file: FileDescriptorProto,
    pub wrapped: BTreeMap<String, (bool, bool)>,
    pub omittable_repeated: BTreeMap<String, BTreeSet<String>>,
    pub field_numbers_json: String,
}

pub(crate) fn generate(baseline: Option<&FieldNumbersBaseline>) -> Result<Generated, String> {
    let mut messages: Vec<DescriptorProto> = Vec::new();
    let mut methods = Vec::new();
    let mut seen = BTreeMap::new();
    let mut wrapped = BTreeMap::new();
    let mut omittable_repeated = BTreeMap::new();
    for descriptor in public_list() {
        let method = method_name(descriptor.name);
        if let Some(existing) = seen.insert(method.clone(), descriptor.name) {
            return Err(format!(
                "procedures `{existing}` and `{}` both map to gRPC method `{method}`",
                descriptor.name
            ));
        }
        let (input, wrap_input) = types::message_for(
            &format!("{method}Input"),
            descriptor.input,
            &mut messages,
            &mut omittable_repeated,
        )?;
        let (output, wrap_output) = types::message_for(
            &format!("{method}Output"),
            descriptor.output,
            &mut messages,
            &mut omittable_repeated,
        )?;
        wrapped.insert(method.clone(), (wrap_input, wrap_output));
        methods.push(MethodDescriptorProto {
            name: Some(method),
            input_type: Some(input),
            output_type: Some(output),
            options: None,
            client_streaming: Some(false),
            server_streaming: Some(descriptor.stream),
        });
    }
    let mut file = FileDescriptorProto {
        name: Some("kxed/rpc.proto".to_owned()),
        package: Some(PACKAGE.to_owned()),
        dependency: Vec::new(),
        message_type: messages,
        enum_type: Vec::new(),
        service: vec![ServiceDescriptorProto {
            name: Some(SERVICE.to_owned()),
            method: methods,
            options: None,
        }],
        options: None,
        source_code_info: None,
        syntax: Some("proto3".to_owned()),
        extension: Vec::new(),
        public_dependency: Vec::new(),
        weak_dependency: Vec::new(),
    };
    apply_baseline(&mut file, baseline)?;
    let field_numbers_json = FieldNumbersBaseline::from_file(&file, baseline)?.to_pretty_json()?;
    Ok(Generated {
        file,
        wrapped,
        omittable_repeated,
        field_numbers_json,
    })
}

/// `chat.send_message` 每段首字母大写：`ChatSendMessage`。只保留 ASCII 字母与数字，首字符保证是字母。
pub(crate) fn method_name(procedure: &str) -> String {
    let mut name = String::with_capacity(procedure.len());
    for segment in procedure.split(|character: char| !character.is_ascii_alphanumeric()) {
        let mut characters = segment.chars();
        if let Some(first) = characters.next() {
            name.push(first.to_ascii_uppercase());
            name.extend(characters);
        }
    }
    if !name.starts_with(|character: char| character.is_ascii_alphabetic()) {
        name.insert(0, 'P');
    }
    name
}

/// 生成的 `.proto` 文本，供客户端用 `protoc` 或 `grpcurl -proto` 生成代码。
pub(crate) fn proto_text(file: &FileDescriptorProto) -> String {
    let mut text = String::from("syntax = \"proto3\";\n\n");
    if let Some(package) = &file.package {
        text.push_str(&format!("package {package};\n\n"));
    }
    for message in &file.message_type {
        types::write_message(&mut text, message, 0);
    }
    for service in &file.service {
        text.push_str(&format!(
            "service {} {{\n",
            service.name.as_deref().unwrap_or("")
        ));
        for method in &service.method {
            let kind = if method.server_streaming.unwrap_or(false) {
                "returns (stream "
            } else {
                "returns ("
            };
            text.push_str(&format!(
                "  rpc {}({}) {}{});\n",
                method.name.as_deref().unwrap_or(""),
                short(&method.input_type),
                kind,
                short(&method.output_type),
            ));
        }
        text.push_str("}\n\n");
    }
    text
}

/// `.kxed.rpc.Empty` 在 proto 文本里写 `Empty`。
fn short(type_name: &Option<String>) -> String {
    type_name
        .as_deref()
        .and_then(|name| name.rsplit('.').next())
        .unwrap_or_default()
        .to_owned()
}

/// 每个字段编号按属性名字母序从 1 开始，同一份 schema 每次生成的编号相同。
pub(crate) fn field(
    name: &str,
    number: i32,
    label: Option<prost_types::field_descriptor_proto::Label>,
    kind: prost_types::field_descriptor_proto::Type,
    type_name: Option<String>,
    oneof_index: Option<i32>,
    proto3_optional: bool,
) -> FieldDescriptorProto {
    FieldDescriptorProto {
        name: Some(name.to_owned()),
        number: Some(number),
        label: label.map(|label| label as i32),
        r#type: Some(kind as i32),
        type_name,
        extendee: None,
        default_value: None,
        oneof_index,
        json_name: Some(name.to_owned()),
        options: None,
        proto3_optional: proto3_optional.then_some(true),
    }
}

#[cfg(test)]
mod tests {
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
        let pool = prost_reflect::DescriptorPool::from_file_descriptor_set(
            prost_types::FileDescriptorSet { file: vec![file] },
        )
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
                        let decoded =
                            DynamicMessage::decode(desc.clone(), encoded.as_slice()).unwrap();
                        let returned = Client::decode(decoded.encode_to_vec().as_slice()).unwrap();
                        assert_eq!(returned, client);
                    }
                }
            }
        }
    }
}
