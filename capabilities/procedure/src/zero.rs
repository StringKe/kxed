//! 即时校验时用户还没填的字段：缺失的必填字段按 schema 的类型补零值，解码才不会因为一个没碰过的字段整体失败，校验结果里属于这些字段的违例由界面按触碰过的字段过滤。

use serde_json::{Map, Value};

/// 嵌套 schema 的展开深度上限，防止自引用类型无限展开。
const DEPTH: usize = 8;

/// `document` 是 `ProcedureDescriptor::input` 的输出（根 schema 加 components）；非对象的 input 原样返回。
pub fn fill_missing(document: &Value, input: Value) -> Value {
    let mut input = input;
    fill(document, &document["schema"], &mut input, 0);
    input
}

fn fill(document: &Value, schema: &Value, value: &mut Value, depth: usize) {
    if depth > DEPTH {
        return;
    }
    let schema = resolve(document, schema);
    match value {
        Value::Object(fields) if schema["allOf"].is_array() => {
            let mut whole = Value::Object(std::mem::take(fields));
            for part in schema["allOf"].as_array().into_iter().flatten() {
                fill(document, part, &mut whole, depth + 1);
            }
            if let Value::Object(filled) = whole {
                *fields = filled;
            }
        }
        Value::Object(fields) => {
            let properties = schema["properties"].as_object();
            let required = schema["required"].as_array();
            for (name, property) in properties.into_iter().flatten() {
                match fields.get_mut(name) {
                    Some(present) => fill(document, property, present, depth + 1),
                    None if required.is_some_and(|names| names.iter().any(|key| key == name)) => {
                        fields.insert(name.clone(), zero(document, property, depth + 1));
                    }
                    None => {}
                }
            }
        }
        Value::Array(items) => {
            for item in items {
                fill(document, &schema["items"], item, depth + 1);
            }
        }
        _ => {}
    }
}

fn zero(document: &Value, schema: &Value, depth: usize) -> Value {
    let schema = resolve(document, schema);
    if let Some(first) = schema["enum"].as_array().and_then(|values| values.first()) {
        return first.clone();
    }
    if let Some(constant) = schema.get("const") {
        return constant.clone();
    }
    let variants = ["oneOf", "anyOf"]
        .iter()
        .find_map(|key| schema[*key].as_array());
    if let Some(variants) = variants {
        return variants
            .iter()
            .find(|variant| kind(resolve(document, variant)) != Some("null"))
            .map_or(Value::Null, |variant| zero(document, variant, depth + 1));
    }
    match kind(schema) {
        Some("string") => Value::String(string_zero(schema["format"].as_str()).to_owned()),
        Some("integer" | "number") => Value::from(0),
        Some("boolean") => Value::Bool(false),
        Some("array") => Value::Array(Vec::new()),
        Some("object") => {
            let mut object = Value::Object(Map::new());
            fill(document, schema, &mut object, depth + 1);
            object
        }
        _ => Value::Null,
    }
}

fn string_zero(format: Option<&str>) -> &'static str {
    match format {
        Some("uuid") => "00000000-0000-0000-0000-000000000000",
        Some("date") => "1970-01-01",
        Some("date-time") => "1970-01-01T00:00:00Z",
        Some("time") => "00:00:00",
        _ => "",
    }
}

fn kind(schema: &Value) -> Option<&str> {
    match &schema["type"] {
        Value::String(kind) => Some(kind.as_str()),
        Value::Array(kinds) => kinds
            .iter()
            .filter_map(Value::as_str)
            .find(|kind| *kind != "null"),
        _ => None,
    }
}

fn resolve<'a>(document: &'a Value, schema: &'a Value) -> &'a Value {
    schema["$ref"]
        .as_str()
        .and_then(|reference| reference.rsplit('/').next())
        .map(|name| &document["components"][name])
        .unwrap_or(schema)
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::json;

    fn document() -> Value {
        json!({
            "schema": {"$ref": "#/components/schemas/Order"},
            "components": {"Order": {
                "type": "object",
                "required": ["sku", "qty", "express", "tags", "lines", "kind", "address"],
                "properties": {
                    "sku": {"type": "string"},
                    "qty": {"type": "integer"},
                    "express": {"type": "boolean"},
                    "tags": {"type": "array", "items": {"type": "string"}},
                    "note": {"type": ["string", "null"]},
                    "kind": {"type": "string", "enum": ["retail", "bulk"]},
                    "lines": {"type": "array", "items": {"$ref": "#/components/schemas/Line"}},
                    "address": {"$ref": "#/components/schemas/Address"}
                }
            }, "Line": {
                "type": "object", "required": ["id"],
                "properties": {"id": {"type": "string", "format": "uuid"}}
            }, "Address": {
                "type": "object", "required": ["city"],
                "properties": {"city": {"type": "string"}}
            }}
        })
    }

    #[test]
    fn missing_required_fields_get_the_zero_of_their_type() {
        let filled = fill_missing(&document(), json!({"sku": "A-1"}));
        assert_eq!(
            filled,
            json!({
                "sku": "A-1", "qty": 0, "express": false, "tags": [], "kind": "retail",
                "lines": [], "address": {"city": ""}
            })
        );
    }

    #[test]
    fn present_values_and_optional_fields_are_left_alone() {
        let input = json!({"sku": "A-1", "note": null, "lines": [{}], "address": {}});
        let filled = fill_missing(&document(), input);
        assert_eq!(filled["note"], Value::Null);
        assert_eq!(
            filled["lines"][0]["id"],
            "00000000-0000-0000-0000-000000000000"
        );
        assert_eq!(filled["address"]["city"], "");
    }

    #[test]
    fn every_part_of_an_all_of_input_is_filled() {
        let document = json!({
            "schema": {"allOf": [
                {"type": "object", "required": ["id"], "properties": {"id": {"type": "integer"}}},
                {"$ref": "#/components/schemas/Address"}
            ]},
            "components": {"Address": {"type": "object", "required": ["city"], "properties": {"city": {"type": "string"}}}}
        });
        assert_eq!(
            fill_missing(&document, json!({})),
            json!({"id": 0, "city": ""})
        );
    }

    #[test]
    fn a_non_object_input_is_returned_unchanged() {
        assert_eq!(
            fill_missing(&json!({"schema": {"default": null}}), Value::Null),
            Value::Null
        );
    }
}
