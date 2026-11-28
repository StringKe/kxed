//! JSON Schema 到 protobuf 的映射：对象变 message，数组变 repeated，标量与 `$ref` 直译。
//! 根是标量时包成单字段的 `value`，gRPC 的 request 与 response 必须是 message。

use crate::rpc_grpc::descriptor::{field, PACKAGE};
use kxed_runtime::procedure::schema::{self, SchemaSet};
use prost_types::field_descriptor_proto::{Label, Type};
use prost_types::{DescriptorProto, FieldDescriptorProto};
use serde_json::Value;
use std::collections::BTreeMap;

/// 已生成的 message 按名字保存，同名只生成一次；`document::validate` 已保证同名只有一种定义。
pub(crate) fn message_for(
    name: &str,
    source: fn() -> Value,
    messages: &mut Vec<DescriptorProto>,
) -> Result<(String, bool), String> {
    let mut builder = Builder {
        messages: BTreeMap::new(),
    };
    let set = schema::normalize(&source())?;
    // 根是标量或数组时没有 properties，`render_value` 会包一层 `value`，调用方据此在 JSON 两侧拆包。
    let wrapped = set.root.get("$ref").is_none()
        && !is_null(&set.root)
        && set.root.get("type").and_then(Value::as_str) != Some("object")
        && set.root.get("properties").is_none();
    let root = builder.render(name, &set)?;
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
}

impl Builder {
    fn render(&mut self, name: &str, set: &SchemaSet) -> Result<String, String> {
        self.render_value(name, &set.root, set)
    }

    fn render_value(
        &mut self,
        name: &str,
        value: &Value,
        set: &SchemaSet,
    ) -> Result<String, String> {
        if let Some(reference) = value.get("$ref").and_then(Value::as_str) {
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
        if is_null(value) {
            self.ensure_empty();
            return Ok(format!(".{PACKAGE}.Empty"));
        }
        if value.get("type").and_then(Value::as_str) == Some("object")
            || value.get("properties").is_some()
        {
            self.object(name, value, set)?;
            return Ok(format!(".{PACKAGE}.{name}"));
        }
        let (kind, type_name) = self.scalar(name, value, set)?;
        let field = field("value", 1, None, kind, type_name);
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
        let properties = value
            .get("properties")
            .and_then(Value::as_object)
            .cloned()
            .unwrap_or_default();
        let mut fields = Vec::with_capacity(properties.len());
        for (index, (field_name, field_schema)) in properties.iter().enumerate() {
            let nested = nested_name(name, field_name);
            let (label, kind, type_name) = self.field(&nested, field_schema, set)?;
            fields.push(field(
                field_name,
                i32::try_from(index + 1).map_err(|_| "too many fields".to_owned())?,
                label,
                kind,
                type_name,
            ));
        }
        if let Some(entry) = self.messages.get_mut(name) {
            entry.field = fields;
        }
        Ok(())
    }

    fn field(
        &mut self,
        nested: &str,
        value: &Value,
        set: &SchemaSet,
    ) -> Result<(Option<Label>, Type, Option<String>), String> {
        if let Some(reference) = value.get("$ref").and_then(Value::as_str) {
            let type_name = reference
                .strip_prefix("#/components/schemas/")
                .ok_or_else(|| format!("`{reference}` is not a component reference"))?;
            if let Some(definition) = set.types.get(type_name) {
                if !self.messages.contains_key(type_name) {
                    self.object(type_name, definition, set)?;
                }
            }
            return Ok((None, Type::Message, Some(format!(".{PACKAGE}.{type_name}"))));
        }
        if is_null(value) {
            self.ensure_empty();
            return Ok((None, Type::Message, Some(format!(".{PACKAGE}.Empty"))));
        }
        let Some(entries) = value.get("type").and_then(Value::as_array) else {
            return self.scalar_field(nested, value, set);
        };
        // utoipa 6 把 `Option<T>` 写成 `type: [t, "null"]`：按 t 生成，缺失即默认值。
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
        self.field(nested, &single, set)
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

/// `.proto` 文本里的 message：字段名与类型名，repeated 写在类型前。
pub(crate) fn write_message(text: &mut String, message: &DescriptorProto, depth: usize) {
    let indent = "  ".repeat(depth);
    text.push_str(&format!(
        "{}message {} {{\n",
        indent,
        message.name.as_deref().unwrap_or("")
    ));
    for field in &message.field {
        let repeated = field.label() == Label::Repeated;
        let kind = short_type(field);
        let name = field.name.as_deref().unwrap_or("");
        let number = field.number();
        text.push_str(&format!(
            "{}  {}{} {} = {};\n",
            indent,
            if repeated { "repeated " } else { "" },
            kind,
            name,
            number
        ));
    }
    text.push_str(&format!("{indent}}}\n\n"));
}

fn short_type(field: &FieldDescriptorProto) -> String {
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
