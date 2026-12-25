//! 表单字段在浏览器里都是字符串：按 procedure input schema 把整数、浮点、布尔与数组字段转成 JSON 类型再交给解码，嵌套对象与数组元素同样处理。
//! 转不过去的值是 rule 为 `type` 的违例，字段路径用 garde 的写法，与 garde 违例合并后走同一条转换。

use kxed_core::FieldViolation;
use serde_json::{Map, Number, Value};

pub(super) const TYPE_RULE: &str = "type";

/// `value` 里转换失败的字段已移除，由调用方补零值后继续校验，`violations` 是它们的违例。
pub(super) struct Coerced {
    pub value: Value,
    pub violations: Vec<FieldViolation>,
}

pub(super) fn coerce(document: &Value, input: Value) -> Coerced {
    let mut violations = Vec::new();
    let value =
        convert(document, &document["schema"], input, "", &mut violations).unwrap_or(Value::Null);
    Coerced { value, violations }
}

fn convert(
    document: &Value,
    schema: &Value,
    value: Value,
    path: &str,
    violations: &mut Vec<FieldViolation>,
) -> Option<Value> {
    let (schema, nullable) = shape(document, schema);
    match (primitive(schema), value) {
        (Some(kind @ ("integer" | "number" | "boolean")), Value::String(text)) => {
            if text.is_empty() && nullable {
                return Some(Value::Null);
            }
            let converted = match kind {
                "integer" => parse_integer(&text),
                "number" => parse_number(&text),
                _ => parse_bool(&text),
            };
            if converted.is_none() {
                reject(violations, path, kind);
            }
            converted
        }
        (Some("array"), Value::String(text)) => match text.trim() {
            "" if nullable => Some(Value::Null),
            "" => Some(Value::Array(Vec::new())),
            listed => match serde_json::from_str::<Vec<Value>>(listed) {
                Ok(items) => convert(document, schema, Value::Array(items), path, violations),
                Err(_) => {
                    reject(violations, path, "array");
                    None
                }
            },
        },
        (Some("array"), Value::Array(items)) => Some(Value::Array(
            items
                .into_iter()
                .enumerate()
                .filter_map(|(index, item)| {
                    let at = format!("{path}[{index}]");
                    convert(document, &schema["items"], item, &at, violations)
                })
                .collect(),
        )),
        (_, Value::Object(fields)) => Some(Value::Object(object(
            document, schema, fields, path, violations,
        ))),
        (_, other) => Some(other),
    }
}

fn object(
    document: &Value,
    schema: &Value,
    mut fields: Map<String, Value>,
    path: &str,
    violations: &mut Vec<FieldViolation>,
) -> Map<String, Value> {
    for (name, property) in properties(document, schema) {
        let Some(value) = fields.remove(name) else {
            continue;
        };
        let at = if path.is_empty() {
            name.clone()
        } else {
            format!("{path}.{name}")
        };
        if let Some(converted) = convert(document, property, value, &at, violations) {
            fields.insert(name.clone(), converted);
        }
    }
    fields
}

/// 字段取自 schema 自己的 `properties` 与 `allOf` 各项的 `properties`：带 `Found` 的 input（`WithId`）是 `id` 与 input 字段的 `allOf`。
fn properties<'a>(document: &'a Value, schema: &'a Value) -> Vec<(&'a String, &'a Value)> {
    let parts = schema["allOf"]
        .as_array()
        .into_iter()
        .flatten()
        .chain([schema]);
    parts
        .filter_map(|part| resolve(document, part)["properties"].as_object())
        .flatten()
        .collect()
}

fn reject(violations: &mut Vec<FieldViolation>, path: &str, expected: &str) {
    violations.push(
        FieldViolation::new(path, TYPE_RULE, type_message(expected))
            .with_param("expected", expected),
    );
}

/// 解开 `$ref`，并把 `Option<T>` 的两种写法（`type: [x, "null"]`、`oneOf: [null, T]`）统一成 T 加可空标记。
fn shape<'a>(document: &'a Value, schema: &'a Value) -> (&'a Value, bool) {
    let schema = resolve(document, schema);
    let mut nullable = schema["type"]
        .as_array()
        .is_some_and(|kinds| kinds.iter().any(|kind| kind == "null"));
    for key in ["oneOf", "anyOf"] {
        let Some(variants) = schema[key].as_array() else {
            continue;
        };
        let is_null = |variant: &&Value| variant["type"] == "null";
        nullable |= variants.iter().any(|variant| is_null(&variant));
        let mut others = variants.iter().filter(|variant| !is_null(variant));
        if let (Some(only), None) = (others.next(), others.next()) {
            return (resolve(document, only), nullable);
        }
    }
    (schema, nullable)
}

fn resolve<'a>(document: &'a Value, schema: &'a Value) -> &'a Value {
    schema["$ref"]
        .as_str()
        .and_then(|reference| reference.rsplit('/').next())
        .map(|name| &document["components"][name])
        .unwrap_or(schema)
}

fn primitive(schema: &Value) -> Option<&str> {
    match &schema["type"] {
        Value::String(kind) => Some(kind.as_str()),
        Value::Array(kinds) => kinds
            .iter()
            .filter_map(Value::as_str)
            .find(|kind| *kind != "null"),
        _ => (schema["properties"].is_object() || schema["allOf"].is_array()).then_some("object"),
    }
}

fn parse_integer(text: &str) -> Option<Value> {
    let text = text.trim();
    text.parse::<i64>()
        .map(Value::from)
        .or_else(|_| text.parse::<u64>().map(Value::from))
        .ok()
}

fn parse_number(text: &str) -> Option<Value> {
    text.trim()
        .parse::<f64>()
        .ok()
        .and_then(Number::from_f64)
        .map(Value::Number)
}

fn parse_bool(text: &str) -> Option<Value> {
    let text = text.trim();
    let is = |words: &[&str]| words.iter().any(|word| text.eq_ignore_ascii_case(word));
    if is(&["true", "yes", "on", "1"]) {
        Some(Value::Bool(true))
    } else if is(&["false", "no", "off", "0"]) {
        Some(Value::Bool(false))
    } else {
        None
    }
}

fn type_message(kind: &str) -> &'static str {
    match kind {
        "integer" => "Enter a whole number.",
        "number" => "Enter a number.",
        "array" => "Enter a list of values.",
        _ => "Choose yes or no.",
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::json;

    fn document() -> Value {
        json!({
            "schema": {"$ref": "#/components/Input"},
            "components": {
                "Input": {"type": "object", "properties": {
                    "priority": {"type": "integer", "minimum": 0, "maximum": 255},
                    "due": {"type": ["integer", "null"]},
                    "done": {"type": "boolean"},
                    "urgent": {"oneOf": [{"type": "null"}, {"type": "boolean"}]},
                    "title": {"type": "string"},
                    "scores": {"type": "array", "items": {"type": "integer"}},
                    "lines": {"type": "array", "items": {"$ref": "#/components/Line"}},
                    "owner": {"oneOf": [{"type": "null"}, {"$ref": "#/components/Owner"}]}
                }},
                "Line": {"type": "object", "properties": {"qty": {"type": "integer"}}},
                "Owner": {"type": "object", "properties": {"age": {"type": "integer"}}}
            }
        })
    }

    #[test]
    fn form_strings_become_the_declared_json_types() {
        let input = json!({"priority": "3", "due": "", "done": "yes", "urgent": "", "title": "42"});
        let coerced = coerce(&document(), input);
        assert!(coerced.violations.is_empty());
        assert_eq!(
            coerced.value,
            json!({"priority": 3, "due": null, "done": true, "urgent": null, "title": "42"})
        );
    }

    #[test]
    fn every_accepted_boolean_spelling_converts() {
        for (text, expected) in [
            ("true", true),
            ("yes", true),
            ("on", true),
            ("1", true),
            ("false", false),
            ("no", false),
            ("off", false),
            ("0", false),
        ] {
            let coerced = coerce(&document(), json!({"done": text}));
            assert_eq!(coerced.value["done"], expected, "{text}");
        }
    }

    #[test]
    fn an_empty_string_is_not_a_false_for_a_required_boolean() {
        let coerced = coerce(&document(), json!({"done": ""}));
        assert_eq!(coerced.violations.len(), 1);
        assert_eq!(coerced.violations[0].field(), "done");
        assert!(coerced.value.get("done").is_none());
    }

    #[test]
    fn arrays_convert_their_elements_and_nested_objects_by_garde_path() {
        let input = json!({
            "scores": ["1", "x", "3"],
            "lines": [{"qty": "2"}, {"qty": "many"}],
            "owner": {"age": "40"}
        });
        let coerced = coerce(&document(), input);
        let mut paths: Vec<_> = coerced
            .violations
            .iter()
            .map(FieldViolation::field)
            .collect();
        paths.sort_unstable();
        assert_eq!(paths, ["lines[1].qty", "scores[1]"]);
        assert!(
            coerced
                .violations
                .iter()
                .all(|violation| violation.rule() == TYPE_RULE)
        );
        assert_eq!(coerced.value["scores"], json!([1, 3]));
        assert_eq!(coerced.value["lines"][0], json!({"qty": 2}));
        assert_eq!(coerced.value["owner"], json!({"age": 40}));
    }

    #[test]
    fn a_text_value_for_an_array_field_is_read_as_a_list() {
        let coerced = coerce(&document(), json!({"scores": "[1, 2]"}));
        assert_eq!(coerced.value["scores"], json!([1, 2]));
        let empty = coerce(&document(), json!({"scores": ""}));
        assert_eq!(empty.value["scores"], json!([]));
        let bad = coerce(&document(), json!({"scores": "1,2"}));
        assert_eq!(bad.violations[0].field(), "scores");
    }

    /// 带 `Found` 又带 input 的 procedure 是 `id` 与 input 字段的 `allOf`，两部分的字段都要转换。
    #[test]
    fn the_fields_of_an_all_of_input_are_converted_too() {
        let document = json!({
            "schema": {"allOf": [
                {"type": "object", "properties": {"id": {"type": "integer"}}},
                {"$ref": "#/components/Edit"}
            ]},
            "components": {"Edit": {"properties": {"amount": {"type": "integer"}}}}
        });
        let coerced = coerce(&document, json!({"id": "7", "amount": "20"}));
        assert!(coerced.violations.is_empty());
        assert_eq!(coerced.value, json!({"id": 7, "amount": 20}));
    }

    #[test]
    fn an_unconvertible_value_is_a_type_violation_on_its_field() {
        let coerced = coerce(&document(), json!({"priority": "high"}));
        assert_eq!(coerced.violations[0].field(), "priority");
        assert_eq!(coerced.violations[0].rule(), TYPE_RULE);
        assert_eq!(coerced.violations[0].message(), "Enter a whole number.");
        assert_eq!(coerced.violations[0].param("expected"), Some("integer"));
    }
}
