//! utoipa 6 对同一个类型能输出几种等价形态，四个生成器与 OpenAPI 投影读同一份规范化结果才不会各写一套。
//! `Option<T>` 有 `type: [x, "null"]` 与 `oneOf: [null, $ref]` 两种，泛型名不是合法标识符，同名类型靠 `#[schema(as)]` 区分。

use serde_json::{Map, Value};
use std::collections::{BTreeMap, BTreeSet};

/// 规范化后的 schema：根 schema 与它（传递）引用的命名类型。`$ref` 保留，名字已清洗。
#[derive(Clone, Debug, PartialEq)]
pub struct SchemaSet {
    pub root: Value,
    pub types: BTreeMap<String, Value>,
}

/// 把 [`super::schema_of`] 的输出规范化。同名类型指向不同定义时报错，名字清洗后相同时同样报错。
pub fn normalize(document: &Value) -> Result<SchemaSet, String> {
    let components: BTreeMap<String, Value> = document
        .get("components")
        .and_then(Value::as_object)
        .map(|entries| {
            entries
                .iter()
                .map(|(name, schema)| (name.clone(), schema.clone()))
                .collect()
        })
        .unwrap_or_default();
    let mut renamed = BTreeMap::new();
    for name in components.keys() {
        let clean = identifier(name);
        if let Some(previous) = renamed.insert(clean.clone(), name.clone()) {
            return Err(format!(
                "component `{previous}` and `{name}` both normalize to `{clean}`; give one of them `#[schema(as = ..)]`"
            ));
        }
    }
    let root = match document.get("schema") {
        // utoipa 把 `()` 写成只有 `default: null` 的 schema，生成器按 `type: "null"` 认出无 input 与无返回值。
        Some(Value::Object(entries))
            if entries.len() == 1 && entries.get("default") == Some(&Value::Null) =>
        {
            serde_json::json!({ "type": "null" })
        }
        other => normalize_value(other.cloned().unwrap_or(Value::Null)),
    };
    let mut types = BTreeMap::new();
    let mut pending: Vec<String> = referenced(&root);
    while let Some(clean) = pending.pop() {
        if types.contains_key(&clean) {
            continue;
        }
        let original = match renamed.get(&clean) {
            Some(original) => original,
            None => {
                return Err(format!(
                    "component `{clean}` is referenced but not defined; derive ToSchema on the type it stands for"
                ));
            }
        };
        let value = normalize_value(components[original].clone());
        pending.extend(referenced(&value));
        types.insert(clean, value);
    }
    Ok(SchemaSet { root, types })
}

/// `$ref` 到 `#/components/schemas/<name>`，只认这一种写法；其余 `$ref` 原样保留。
fn ref_name(reference: &str) -> Option<&str> {
    reference.strip_prefix("#/components/schemas/")
}

/// 引用到的类型名，按规范化后的写法返回。
fn referenced(value: &Value) -> Vec<String> {
    let mut found = BTreeSet::new();
    collect_refs(value, &mut found);
    found.into_iter().map(|name| identifier(&name)).collect()
}

fn collect_refs(value: &Value, found: &mut BTreeSet<String>) {
    match value {
        Value::Object(entries) => {
            if let Some(reference) = entries.get("$ref").and_then(Value::as_str) {
                if let Some(name) = ref_name(reference) {
                    found.insert(name.to_owned());
                }
            }
            for nested in entries.values() {
                collect_refs(nested, found);
            }
        }
        Value::Array(items) => {
            for item in items {
                collect_refs(item, found);
            }
        }
        _ => {}
    }
}

fn normalize_value(value: Value) -> Value {
    match value {
        Value::Object(mut entries) => {
            if let Some(reference) = entries
                .get("$ref")
                .and_then(Value::as_str)
                .map(str::to_owned)
            {
                if let Some(name) = ref_name(&reference) {
                    entries.insert(
                        "$ref".to_owned(),
                        Value::String(format!("#/components/schemas/{}", identifier(name))),
                    );
                }
            }
            let normalized: Map<String, Value> = entries
                .into_iter()
                .map(|(key, nested)| (key, normalize_value(nested)))
                .collect();
            nullable_ref(normalized)
        }
        Value::Array(items) => Value::Array(items.into_iter().map(normalize_value).collect()),
        other => other,
    }
}

/// `oneOf: [null, $ref]` 与 `anyOf: [null, $ref]` 是 `Option<T>` 的空值形态：能写成 `type: [.., "null"]` 的改写成它，引用与复合 schema 加不上 `type`，统一成 `oneOf: [<引用>, { "type": "null" }]`，生成器按这两种确定形态判可选字段。
fn nullable_ref(mut entries: Map<String, Value>) -> Value {
    let key = if entries.contains_key("oneOf") {
        "oneOf"
    } else if entries.contains_key("anyOf") {
        "anyOf"
    } else {
        return Value::Object(entries);
    };
    let Some(Value::Array(mut variants)) = entries.remove(key) else {
        return Value::Object(entries);
    };
    let is_null = |value: &Value| matches!(value, Value::Object(entry) if matches!(entry.get("type").and_then(Value::as_str), Some("null")));
    if variants.len() != 2 || !variants.iter().any(is_null) {
        entries.insert(key.to_owned(), Value::Array(variants));
        return Value::Object(entries);
    }
    variants.retain(|value| !is_null(value));
    let Some(Value::Object(inner)) = variants.pop() else {
        entries.insert(key.to_owned(), Value::Array(variants));
        return Value::Object(entries);
    };
    let null = Value::Object(Map::from_iter([(
        "type".to_owned(),
        Value::String("null".to_owned()),
    )]));
    let nullable = match inner.get("type") {
        Some(Value::String(kind)) => Value::Array(vec![
            Value::String(kind.clone()),
            Value::String("null".to_owned()),
        ]),
        Some(Value::Array(kinds)) => {
            let mut kinds = kinds.clone();
            kinds.push(Value::String("null".to_owned()));
            Value::Array(kinds)
        }
        _ => {
            entries.insert(
                "oneOf".to_owned(),
                Value::Array(vec![Value::Object(inner), null]),
            );
            return Value::Object(entries);
        }
    };
    for (name, value) in inner {
        entries.entry(name).or_insert(value);
    }
    entries.insert("type".to_owned(), nullable);
    Value::Object(entries)
}

/// 泛型名与带路径的 `#[schema(as)]` 值里只有标识符字符能留在名字里：`Collection_Order` 与 `a::B` 都清洗成合法标识符。
pub fn identifier(name: &str) -> String {
    let cleaned: String = name
        .chars()
        .map(|character| {
            if character.is_ascii_alphanumeric() {
                character
            } else {
                '_'
            }
        })
        .collect();
    let trimmed = cleaned.trim_matches('_');
    let candidate = if trimmed.is_empty() {
        "Schema"
    } else {
        trimmed
    };
    match candidate.chars().next() {
        Some(first) if first.is_ascii_digit() => format!("_{candidate}"),
        _ => candidate.to_owned(),
    }
}

#[cfg(test)]
mod tests {
    use super::{identifier, normalize};
    use serde_json::json;

    #[test]
    fn references_are_renamed_and_pulled_in_transitively() {
        let document = json!({
            "schema": { "$ref": "#/components/schemas/orders::Order" },
            "components": {
                "orders::Order": { "type": "object", "properties": { "item": { "$ref": "#/components/schemas/Collection_Item" } } },
                "Collection_Item": { "type": "object" }
            }
        });
        let set = normalize(&document).unwrap();
        assert_eq!(set.root["$ref"], "#/components/schemas/orders__Order");
        assert_eq!(
            set.types["orders__Order"]["properties"]["item"]["$ref"],
            "#/components/schemas/Collection_Item"
        );
        assert!(set.types.contains_key("Collection_Item"));
    }

    #[test]
    fn option_becomes_a_nullable_type_and_keeps_the_reference() {
        let document = json!({
            "schema": { "type": "object", "properties": {
                "note": { "oneOf": [{ "type": "null" }, { "$ref": "#/components/schemas/Note" }] },
                "title": { "anyOf": [{ "type": "null" }, { "type": "string" }] }
            } },
            "components": { "Note": { "type": "object" } }
        });
        let set = normalize(&document).unwrap();
        // 引用加不上 `type`，空值排在后面，生成器按位置判可选字段。
        assert_eq!(
            set.root["properties"]["note"],
            json!({ "oneOf": [{ "$ref": "#/components/schemas/Note" }, { "type": "null" }] })
        );
        assert_eq!(
            set.root["properties"]["title"],
            json!({ "type": ["string", "null"] })
        );
    }

    #[test]
    fn two_components_that_normalize_alike_are_rejected() {
        let document = json!({
            "schema": { "type": "object" },
            "components": { "a::B": { "type": "object" }, "a__B": { "type": "object" } }
        });
        assert!(
            normalize(&document)
                .unwrap_err()
                .contains("both normalize to `a__B`")
        );
    }

    #[test]
    fn identifiers_keep_only_word_characters_and_never_start_with_a_digit() {
        assert_eq!(identifier("Collection_Order"), "Collection_Order");
        assert_eq!(identifier("orders::Order"), "orders__Order");
        assert_eq!(identifier("2fa"), "_2fa");
        assert_eq!(identifier("::"), "Schema");
    }
}
