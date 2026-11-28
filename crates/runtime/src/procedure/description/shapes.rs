use serde_json::{Map, Value};
use std::collections::BTreeMap;

/// `$ref` 指向的类型名。
pub fn ref_name(schema: &Value) -> Option<&str> {
    schema
        .get("$ref")
        .and_then(Value::as_str)
        .and_then(|reference| reference.strip_prefix("#/components/schemas/"))
}

/// 去掉可空后的 schema 与是否可空：`type: [x, "null"]` 变回 `type: x`，`oneOf: [<引用>, null]` 变回引用。
pub fn split_nullable(schema: &Value) -> (Value, bool) {
    let Value::Object(entries) = schema else {
        return (schema.clone(), false);
    };
    if let Some(Value::Array(kinds)) = entries.get("type") {
        let rest: Vec<&Value> = kinds
            .iter()
            .filter(|kind| kind.as_str() != Some("null"))
            .collect();
        if rest.len() < kinds.len() {
            let mut inner = entries.clone();
            match rest.as_slice() {
                [single] => inner.insert("type".to_owned(), (*single).clone()),
                _ => inner.insert(
                    "type".to_owned(),
                    Value::Array(rest.into_iter().cloned().collect()),
                ),
            };
            return (Value::Object(inner), true);
        }
    }
    if let Some(Value::Array(variants)) = entries.get("oneOf") {
        if let [inner, null] = variants.as_slice() {
            if null.get("type").and_then(Value::as_str) == Some("null") {
                return (inner.clone(), true);
            }
        }
    }
    (schema.clone(), false)
}

/// 全部成员都是对象的 `allOf`（`WithId` 的投影）合并成一个对象 schema：引用按命名类型展开，嵌套 `allOf` 递归合并，`required` 取并集。
/// 不是 `allOf`、有成员不是对象、同名属性的 schema 不同或嵌套超过 8 层时返回 `None`，调用方保持原 schema。
pub fn merge_all_of(schema: &Value, named: &BTreeMap<String, Value>) -> Option<Value> {
    merge_parts(schema, named, 0)
}

fn merge_parts(schema: &Value, named: &BTreeMap<String, Value>, depth: usize) -> Option<Value> {
    let parts = schema.get("allOf")?.as_array()?;
    if depth > 8 {
        return None;
    }
    let mut properties = Map::new();
    let mut required: Vec<Value> = Vec::new();
    let mut description = None;
    for part in parts {
        let target = match ref_name(part) {
            Some(name) => named.get(name)?,
            None => part,
        };
        let merged;
        let object = if target.get("allOf").is_some() {
            merged = merge_parts(target, named, depth + 1)?;
            &merged
        } else {
            target
        };
        let entries = object.as_object()?;
        let is_object = entries.get("type").and_then(Value::as_str) == Some("object")
            || entries.contains_key("properties");
        let composite = ["oneOf", "anyOf", "enum"]
            .iter()
            .any(|key| entries.contains_key(*key));
        if !is_object || composite {
            return None;
        }
        for (field, property) in entries
            .get("properties")
            .and_then(Value::as_object)
            .into_iter()
            .flatten()
        {
            match properties.get(field) {
                Some(existing) if existing != property => return None,
                Some(_) => {}
                None => {
                    properties.insert(field.clone(), property.clone());
                }
            }
        }
        for name in entries
            .get("required")
            .and_then(Value::as_array)
            .into_iter()
            .flatten()
        {
            if !required.contains(name) {
                required.push(name.clone());
            }
        }
        if description.is_none() {
            description = entries.get("description").cloned();
        }
    }
    let mut object = Map::new();
    object.insert("type".to_owned(), Value::String("object".to_owned()));
    object.insert("properties".to_owned(), Value::Object(properties));
    if !required.is_empty() {
        object.insert("required".to_owned(), Value::Array(required));
    }
    if let Some(description) = description {
        object.insert("description".to_owned(), description);
    }
    Some(Value::Object(object))
}

/// 内部标签 enum 的一个分支：`(标签值, 分支 schema)`。
pub type Variant = (String, Map<String, Value>);

/// 内部标签 enum（`#[serde(tag = "..")]`）的标签字段与各分支。
/// 读 `discriminator.propertyName`；没有时要求每个分支都是对象，且有同一个只取单值的必填字段。
pub fn tagged_union(schema: &Value) -> Option<(String, Vec<Variant>)> {
    let variants = schema.get("oneOf")?.as_array()?;
    let objects: Vec<&Map<String, Value>> = variants
        .iter()
        .map(Value::as_object)
        .collect::<Option<_>>()?;
    let declared = schema
        .get("discriminator")
        .and_then(|discriminator| discriminator.get("propertyName"))
        .and_then(Value::as_str);
    let candidates: Vec<String> = match declared {
        Some(name) => vec![name.to_owned()],
        None => objects
            .first()?
            .get("properties")?
            .as_object()?
            .keys()
            .cloned()
            .collect(),
    };
    candidates.into_iter().find_map(|tag| {
        let values = objects
            .iter()
            .map(|object| {
                single_value(object.get("properties")?.get(&tag)?)
                    .map(|value| (value, (*object).clone()))
            })
            .collect::<Option<Vec<_>>>()?;
        Some((tag, values))
    })
}

fn single_value(schema: &Value) -> Option<String> {
    if let Some(Value::String(value)) = schema.get("const") {
        return Some(value.clone());
    }
    match schema.get("enum")?.as_array()?.as_slice() {
        [Value::String(value)] => Some(value.clone()),
        _ => None,
    }
}

/// 只由字符串字面量组成的 enum（无数据的 Rust enum）。
pub fn string_enum(schema: &Value) -> Option<Vec<String>> {
    schema
        .get("enum")?
        .as_array()?
        .iter()
        .map(|value| value.as_str().map(str::to_owned))
        .collect()
}

/// `()` 规范化后是 `type: "null"`：没有 input 或没有返回值。
pub fn is_unit(schema: &Value) -> bool {
    schema.get("type").and_then(Value::as_str) == Some("null")
        || schema.as_object().is_some_and(Map::is_empty)
}

/// 没有上界、或上界超过 2^53 - 1 的 `int64`/`uint64`：超出部分在 JS 与 PHP 的浮点里会丢精度。
pub fn is_wide_int64(schema: &Value) -> bool {
    const JS_SAFE_MAX: f64 = 9_007_199_254_740_991.0;
    matches!(
        schema.get("format").and_then(Value::as_str),
        Some("int64" | "uint64")
    ) && schema
        .get("maximum")
        .and_then(Value::as_f64)
        .is_none_or(|maximum| maximum.abs() > JS_SAFE_MAX)
}
