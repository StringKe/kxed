//! 规范化 schema 到 Java 类型：对象是 record，字符串 enum 是 enum，内部标签 enum 是带 `@JsonTypeInfo` 的 sealed interface；内联的对象按所在位置起名提升成嵌套类型。Java 没有类型别名，标量与无标签联合的命名类型在引用处内联，无标签联合写成 `JsonNode`。
//! 全部成员都是对象的 `allOf`（`WithId`）合并成一个 record，字段是 `id` 加表单字段。

use crate::rpc::codegen::java::names::{
    RESERVED, constant, javadoc, member, one_line, pascal, with_params,
};
use kxed_runtime::procedure::description::{
    merge_all_of, ref_name, split_nullable, string_enum, tagged_union,
};
use serde_json::{Map, Value};
use std::collections::BTreeMap;

pub struct Types<'a> {
    named: &'a BTreeMap<String, Value>,
    /// 已产出的声明，键是类型名；命名类型与提升出的内联类型共用一张表，同名即冲突。
    pub declarations: BTreeMap<String, String>,
}

impl<'a> Types<'a> {
    pub fn new(named: &'a BTreeMap<String, Value>) -> Self {
        Self {
            named,
            declarations: BTreeMap::new(),
        }
    }

    /// 命名类型里能写成 Java 声明的那些（对象、enum、标签联合）各产出一份声明。
    pub fn declare_named(&mut self) -> Result<(), String> {
        for (name, schema) in self.named {
            if declarable(schema) {
                self.declare(name, schema)?;
            }
        }
        Ok(())
    }

    /// `context` 是内联对象被提升时的类型名；`boxed` 为真时标量写成包装类型（可空字段与泛型参数）。
    pub fn java_type(
        &mut self,
        schema: &Value,
        context: &str,
        boxed: bool,
    ) -> Result<String, String> {
        let (schema, nullable) = split_nullable(schema);
        let boxed = boxed || nullable;
        if let Some(name) = ref_name(&schema) {
            let target = self
                .named
                .get(name)
                .ok_or_else(|| format!("type `{name}` is referenced but not described"))?;
            if declarable(target) {
                return Ok(name.to_owned());
            }
            return self.java_type(&target.clone(), name, boxed);
        }
        let schema = merge_all_of(&schema, self.named).unwrap_or(schema);
        if declarable(&schema) {
            self.declare(context, &schema)?;
            return Ok(context.to_owned());
        }
        let kind = match schema.get("type") {
            Some(Value::String(kind)) => kind.as_str(),
            _ => return Ok("JsonNode".to_owned()),
        };
        Ok(match kind {
            "string" => "String".to_owned(),
            "boolean" => if boxed { "Boolean" } else { "boolean" }.to_owned(),
            "number" => if boxed { "Double" } else { "double" }.to_owned(),
            "integer" if fits_int(&schema) => if boxed { "Integer" } else { "int" }.to_owned(),
            "integer" => if boxed { "Long" } else { "long" }.to_owned(),
            "array" => {
                let item = schema.get("items").cloned().unwrap_or(Value::Null);
                format!(
                    "List<{}>",
                    self.java_type(&item, &format!("{context}Item"), true)?
                )
            }
            "object" => match schema.get("additionalProperties") {
                Some(Value::Object(value)) => format!(
                    "Map<String, {}>",
                    self.java_type(
                        &Value::Object(value.clone()),
                        &format!("{context}Value"),
                        true
                    )?
                ),
                _ => "Map<String, JsonNode>".to_owned(),
            },
            _ => "JsonNode".to_owned(),
        })
    }

    fn declare(&mut self, name: &str, schema: &Value) -> Result<(), String> {
        if RESERVED.contains(&name) {
            return Err(format!(
                "type `{name}` clashes with a name of the generated client; rename it with #[schema(as = ..)]"
            ));
        }
        if self.declarations.contains_key(name) {
            return if self.named.contains_key(name) {
                Ok(())
            } else {
                Err(format!(
                    "two inline types are both named `{name}`; give one of them a named type"
                ))
            };
        }
        self.declarations.insert(name.to_owned(), String::new());
        let description = schema
            .get("description")
            .and_then(Value::as_str)
            .unwrap_or_default()
            .trim()
            .to_owned();
        let text = if let Some((tag, variants)) = tagged_union(schema) {
            format!(
                "{}{}",
                javadoc(&description, "    "),
                self.union(name, &tag, &variants)?
            )
        } else if let Some(values) = string_enum(schema) {
            format!(
                "{}{}",
                javadoc(&description, "    "),
                enumeration(name, &values)
            )
        } else {
            let entries = schema.as_object().cloned().unwrap_or_default();
            let (components, params) = self.components(name, &entries, None, "        ")?;
            format!(
                "{}    @JsonInclude(JsonInclude.Include.NON_NULL)\n    public record {name}({components}) {{}}\n",
                javadoc(&with_params(&description, &params), "    ")
            )
        };
        self.declarations.insert(name.to_owned(), text);
        Ok(())
    }

    fn union(
        &mut self,
        name: &str,
        tag: &str,
        variants: &[(String, Map<String, Value>)],
    ) -> Result<String, String> {
        let mut types = Vec::new();
        let mut records = Vec::new();
        for (value, schema) in variants {
            let mut variant = pascal(value);
            if variant == name {
                variant.push_str("Variant");
            }
            types.push(format!(
                "        @JsonSubTypes.Type(value = {name}.{variant}.class, name = {})",
                Value::String(value.clone())
            ));
            let (components, params) = self.components(
                &format!("{name}{variant}"),
                schema,
                Some(tag),
                "            ",
            )?;
            let doc = javadoc(
                &with_params(
                    schema
                        .get("description")
                        .and_then(Value::as_str)
                        .unwrap_or_default()
                        .trim(),
                    &params,
                ),
                "        ",
            );
            records.push(format!("{doc}        @JsonInclude(JsonInclude.Include.NON_NULL)\n        record {variant}({components}) implements {name} {{}}"));
        }
        Ok(format!(
            "    @JsonTypeInfo(use = JsonTypeInfo.Id.NAME, include = JsonTypeInfo.As.PROPERTY, property = {})\n    @JsonSubTypes({{\n{}\n    }})\n    public sealed interface {name} {{\n{}\n    }}\n",
            Value::String(tag.to_owned()),
            types.join(",\n"),
            records.join("\n\n")
        ))
    }

    /// record 的组件列表与各组件的说明（写进 record 的 `@param`）；`skip` 是标签联合里由 Jackson 写入的标签字段。
    fn components(
        &mut self,
        owner: &str,
        schema: &Map<String, Value>,
        skip: Option<&str>,
        pad: &str,
    ) -> Result<(String, Vec<(String, String)>), String> {
        let required: Vec<&str> = schema
            .get("required")
            .and_then(Value::as_array)
            .map(|names| names.iter().filter_map(Value::as_str).collect())
            .unwrap_or_default();
        let Some(properties) = schema.get("properties").and_then(Value::as_object) else {
            return Ok((String::new(), Vec::new()));
        };
        let mut lines = Vec::new();
        let mut params = Vec::new();
        for (field, property) in properties
            .iter()
            .filter(|(field, _)| Some(field.as_str()) != skip)
        {
            let ty = self.java_type(
                property,
                &format!("{owner}{}", pascal(field)),
                !required.contains(&field.as_str()),
            )?;
            if let Some(text) = property
                .get("description")
                .and_then(Value::as_str)
                .filter(|text| !text.trim().is_empty())
            {
                params.push((member(field), one_line(text)));
            }
            lines.push(format!(
                "{pad}@JsonProperty({}) {ty} {}",
                Value::String(field.clone()),
                member(field)
            ));
        }
        if lines.is_empty() {
            return Ok((String::new(), params));
        }
        Ok((format!("\n{}\n{}", lines.join(",\n"), &pad[4..]), params))
    }
}

/// `i32` 写成 `int`；`u32` 也标 `int32` 但带 `minimum: 0`，上界超过 `int` 时写成 `long`。
fn fits_int(schema: &Value) -> bool {
    if schema.get("format").and_then(Value::as_str) != Some("int32") {
        return false;
    }
    let unsigned = schema
        .get("minimum")
        .and_then(Value::as_f64)
        .is_some_and(|minimum| minimum >= 0.0);
    !unsigned
        || schema
            .get("maximum")
            .and_then(Value::as_f64)
            .is_some_and(|maximum| maximum <= f64::from(i32::MAX))
}

fn declarable(schema: &Value) -> bool {
    let (schema, _) = split_nullable(schema);
    ref_name(&schema).is_none()
        && (tagged_union(&schema).is_some()
            || string_enum(&schema).is_some()
            || schema
                .get("properties")
                .and_then(Value::as_object)
                .is_some_and(|properties| !properties.is_empty()))
}

fn enumeration(name: &str, values: &[String]) -> String {
    let constants: Vec<String> = values
        .iter()
        .map(|value| {
            format!(
                "        @JsonProperty({}) {}",
                Value::String(value.clone()),
                constant(value)
            )
        })
        .collect();
    format!(
        "    public enum {name} {{\n{}\n    }}\n",
        constants.join(",\n")
    )
}
