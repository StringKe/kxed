//! JSON Schema 到 protobuf 的映射：对象变 message，数组变 repeated，标量与 `$ref` 直译。
//! 根是标量时包成单字段的 `value`，gRPC 的 request 与 response 必须是 message。

use crate::rpc::grpc::descriptor::{PACKAGE, field};
use kxed_runtime::procedure::description::{merge_all_of, split_nullable};
use kxed_runtime::procedure::schema::{self, SchemaSet};
use prost_types::field_descriptor_proto::{Label, Type};
use prost_types::{DescriptorProto, FieldDescriptorProto, OneofDescriptorProto};
use serde_json::Value;
use std::collections::{BTreeMap, BTreeSet};

/// 已生成的 message 按名字保存，同名只生成一次；`document::validate` 已保证同名只有一种定义。
pub(crate) fn message_for(
    name: &str,
    source: fn() -> Value,
    messages: &mut Vec<DescriptorProto>,
    omittable_repeated: &mut BTreeMap<String, BTreeSet<String>>,
) -> Result<(String, bool), String> {
    let mut builder = Builder {
        messages: BTreeMap::new(),
        omittable_repeated: BTreeMap::new(),
    };
    let set = schema::normalize(&source())?;
    let merged_root = merge_all_of(&set.root, &set.types);
    let root_schema = merged_root.as_ref().unwrap_or(&set.root);
    // 根是标量或数组时没有 properties，`render_value` 会包一层 `value`，调用方据此在 JSON 两侧拆包。
    let wrapped = root_schema.get("$ref").is_none()
        && !is_null(root_schema)
        && root_schema.get("type").and_then(Value::as_str) != Some("object")
        && root_schema.get("properties").is_none();
    let root = builder.render_value(name, &set.root, &set)?;
    for (full_name, fields) in builder.omittable_repeated {
        omittable_repeated
            .entry(full_name)
            .or_default()
            .extend(fields);
    }
    for message in builder.messages.into_values() {
        match messages
            .iter()
            .find(|existing| existing.name == message.name)
        {
            Some(existing) if *existing != message => {
                return Err(format!(
                    "type `{}` has two different definitions; give one of them #[schema(as = ..)]",
                    message.name.unwrap_or_default()
                ));
            }
            Some(_) => {}
            None => messages.push(message),
        }
    }
    Ok((root, wrapped))
}

struct Builder {
    messages: BTreeMap<String, DescriptorProto>,
    omittable_repeated: BTreeMap<String, BTreeSet<String>>,
}

impl Builder {
    fn render_value(
        &mut self,
        name: &str,
        value: &Value,
        set: &SchemaSet,
    ) -> Result<String, String> {
        let merged = merge_all_of(value, &set.types);
        let effective = merged.as_ref().unwrap_or(value);
        if let Some(reference) = effective.get("$ref").and_then(Value::as_str) {
            let type_name = reference
                .strip_prefix("#/components/schemas/")
                .ok_or_else(|| format!("`{reference}` is not a component reference"))?;
            let definition = set
                .types
                .get(type_name)
                .ok_or_else(|| format!("type `{type_name}` is referenced but not defined"))?;
            if !self.messages.contains_key(type_name) {
                self.object(type_name, definition, set)?;
            }
            return Ok(format!(".{PACKAGE}.{type_name}"));
        }
        if is_null(effective) {
            self.ensure_empty();
            return Ok(format!(".{PACKAGE}.Empty"));
        }
        if effective.get("type").and_then(Value::as_str) == Some("object")
            || effective.get("properties").is_some()
        {
            self.object(name, value, set)?;
            return Ok(format!(".{PACKAGE}.{name}"));
        }
        let (label, kind, type_name) = self.scalar_field(name, effective, set)?;
        let field = field("value", 1, label, kind, type_name, None, false);
        self.messages.insert(
            name.to_owned(),
            DescriptorProto {
                name: Some(name.to_owned()),
                field: vec![field],
                ..DescriptorProto::default()
            },
        );
        Ok(format!(".{PACKAGE}.{name}"))
    }

    fn ensure_empty(&mut self) {
        self.messages
            .entry("Empty".to_owned())
            .or_insert_with(|| DescriptorProto {
                name: Some("Empty".to_owned()),
                ..DescriptorProto::default()
            });
    }

    fn object(&mut self, name: &str, value: &Value, set: &SchemaSet) -> Result<(), String> {
        if self.messages.contains_key(name) {
            return Ok(());
        }
        self.messages.insert(
            name.to_owned(),
            DescriptorProto {
                name: Some(name.to_owned()),
                ..DescriptorProto::default()
            },
        );
        let merged = merge_all_of(value, &set.types);
        let from_all_of = merged.is_some();
        let value = merged.as_ref().unwrap_or(value);
        let properties = value
            .get("properties")
            .and_then(Value::as_object)
            .cloned()
            .unwrap_or_default();
        let required: BTreeSet<&str> = value
            .get("required")
            .and_then(Value::as_array)
            .into_iter()
            .flatten()
            .filter_map(Value::as_str)
            .collect();
        let mut fields = Vec::with_capacity(properties.len());
        let mut oneofs = Vec::new();
        for (index, (field_name, field_schema)) in properties.iter().enumerate() {
            let nested = nested_name(name, field_name);
            let (inner, nullable) = split_nullable(field_schema);
            let (mut label, kind, type_name) = self.field(&nested, &inner, set)?;
            // 非 required（含 Option<T> 与 #[serde(default)]）以及 allOf 合并出的绑定 id 字段启用 proto3 optional，防止缺省 id 误合成 0/""。
            let omittable = nullable || !required.contains(field_name.as_str());
            let bound_id = from_all_of && field_name == "id";
            if omittable && label == Some(Label::Repeated) {
                self.omittable_repeated
                    .entry(format!("{PACKAGE}.{name}"))
                    .or_default()
                    .insert(field_name.clone());
            }
            let proto3_optional = (omittable || bound_id) && label != Some(Label::Repeated);
            let oneof_index = if proto3_optional {
                label = Some(Label::Optional);
                let idx = i32::try_from(oneofs.len())
                    .map_err(|_| "too many optional fields".to_owned())?;
                oneofs.push(OneofDescriptorProto {
                    name: Some(format!("_{field_name}")),
                    options: None,
                });
                Some(idx)
            } else {
                None
            };
            fields.push(field(
                field_name,
                i32::try_from(index + 1).map_err(|_| "too many fields".to_owned())?,
                label,
                kind,
                type_name,
                oneof_index,
                proto3_optional,
            ));
        }
        if let Some(entry) = self.messages.get_mut(name) {
            entry.field = fields;
            entry.oneof_decl = oneofs;
        }
        Ok(())
    }

    fn field(
        &mut self,
        nested: &str,
        value: &Value,
        set: &SchemaSet,
    ) -> Result<(Option<Label>, Type, Option<String>), String> {
        let (value, _) = split_nullable(value);
        let merged = merge_all_of(&value, &set.types);
        let value = merged.as_ref().unwrap_or(&value);
        if let Some(reference) = value.get("$ref").and_then(Value::as_str) {
            let type_name = reference
                .strip_prefix("#/components/schemas/")
                .ok_or_else(|| format!("`{reference}` is not a component reference"))?;
            if let Some(definition) = set.types.get(type_name)
                && !self.messages.contains_key(type_name)
            {
                self.object(type_name, definition, set)?;
            }
            return Ok((None, Type::Message, Some(format!(".{PACKAGE}.{type_name}"))));
        }
        if is_null(value)
            || value
                .get("type")
                .and_then(Value::as_array)
                .is_some_and(Vec::is_empty)
        {
            self.ensure_empty();
            return Ok((None, Type::Message, Some(format!(".{PACKAGE}.Empty"))));
        }
        if let Some(entries) = value.get("type").and_then(Value::as_array) {
            let Some(first) = entries
                .iter()
                .filter_map(Value::as_str)
                .find(|kind| *kind != "null")
            else {
                self.ensure_empty();
                return Ok((None, Type::Message, Some(format!(".{PACKAGE}.Empty"))));
            };
            let mut single = value.clone();
            if let Some(map) = single.as_object_mut() {
                map.insert("type".to_owned(), Value::String(first.to_owned()));
            }
            return self.field(nested, &single, set);
        }
        self.scalar_field(nested, value, set)
    }

    fn scalar_field(
        &mut self,
        nested: &str,
        value: &Value,
        set: &SchemaSet,
    ) -> Result<(Option<Label>, Type, Option<String>), String> {
        if value.get("type").and_then(Value::as_str) == Some("array") {
            let items = value.get("items").cloned().unwrap_or(Value::Null);
            let (_, kind, type_name) = self.field(&format!("{nested}Item"), &items, set)?;
            return Ok((Some(Label::Repeated), kind, type_name));
        }
        let (kind, type_name) = self.scalar(nested, value, set)?;
        Ok((None, kind, type_name))
    }

    fn scalar(
        &mut self,
        nested: &str,
        value: &Value,
        set: &SchemaSet,
    ) -> Result<(Type, Option<String>), String> {
        Ok(match value.get("type").and_then(Value::as_str) {
            Some("string") => (Type::String, None),
            Some("integer") => (Type::Int64, None),
            Some("number") => (Type::Double, None),
            Some("boolean") => (Type::Bool, None),
            Some("array") => {
                let items = value.get("items").cloned().unwrap_or(Value::Null);
                let (_, kind, type_name) = self.field(&format!("{nested}Item"), &items, set)?;
                (kind, type_name)
            }
            Some("object") => {
                self.object(nested, value, set)?;
                (Type::Message, Some(format!(".{PACKAGE}.{nested}")))
            }
            _ => (Type::String, None),
        })
    }
}

fn is_null(value: &Value) -> bool {
    value.get("type").and_then(Value::as_str) == Some("null")
}

/// 嵌套类型名：父名加字段名的驼峰，避免与顶层类型重名。
fn nested_name(parent: &str, field: &str) -> String {
    let mut name = String::with_capacity(parent.len() + field.len());
    name.push_str(parent);
    let mut characters = field.chars();
    if let Some(first) = characters.next() {
        name.push(first.to_ascii_uppercase());
        name.extend(characters);
    }
    name
}

/// `.proto` 文本里的 message：字段名与类型名，repeated 写在类型前，保留号写入 `reserved`。
pub(crate) fn write_message(text: &mut String, message: &DescriptorProto, depth: usize) {
    let indent = "  ".repeat(depth);
    text.push_str(&format!(
        "{}message {} {{\n",
        indent,
        message.name.as_deref().unwrap_or("")
    ));
    if !message.reserved_range.is_empty() {
        let parts: Vec<String> = message
            .reserved_range
            .iter()
            .filter_map(|range| {
                let start = range.start?;
                let end = range.end?;
                if end <= start {
                    return None;
                }
                if end == start + 1 {
                    Some(start.to_string())
                } else {
                    Some(format!("{start} to {}", end - 1))
                }
            })
            .collect();
        if !parts.is_empty() {
            text.push_str(&format!("{indent}  reserved {};\n", parts.join(", ")));
        }
    }
    for field in &message.field {
        let prefix = if field.label() == Label::Repeated {
            "repeated "
        } else if field.proto3_optional() {
            "optional "
        } else {
            ""
        };
        let kind = short_type(field);
        let name = field.name.as_deref().unwrap_or("");
        let number = field.number();
        text.push_str(&format!("{indent}  {prefix}{kind} {name} = {number};\n"));
    }
    text.push_str(&format!("{indent}}}\n\n"));
}

pub(super) fn short_type(field: &FieldDescriptorProto) -> String {
    if let Some(name) = &field.type_name {
        return name.rsplit('.').next().unwrap_or_default().to_owned();
    }
    match field.r#type() {
        Type::String => "string",
        Type::Int64 => "int64",
        Type::Double => "double",
        Type::Bool => "bool",
        _ => "string",
    }
    .to_owned()
}
