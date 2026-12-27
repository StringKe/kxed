//! 由 describe 的 schema 生成 protobuf 描述：一个 package、一个 service，每个对外 procedure 一个 method。
//! method 名由 procedure 名逐段首字母大写得到，稳定且客户端可预测；重名的 procedure 在启动期报错。

pub(crate) mod baseline;
#[cfg(test)]
mod baseline_tests;
#[cfg(test)]
mod tests;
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
