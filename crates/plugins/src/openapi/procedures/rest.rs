use super::base_operation;
use kxed_runtime::procedure::description::{merge_all_of, ref_name, split_nullable};
use kxed_runtime::procedure::{HttpMethod, HttpRoute, ProcedureDescriptor};
use serde_json::{json, Map, Value};
use std::collections::BTreeMap;

pub(super) fn rest_operation(
    descriptor: &ProcedureDescriptor,
    route: HttpRoute,
    input: Option<Value>,
    output: Option<Value>,
    types: &Map<String, Value>,
    schemes: &[String],
) -> Value {
    let status = route.status.unwrap_or(200);
    let mut operation = base_operation(
        descriptor,
        format!("{}.http", descriptor.name),
        "http",
        status,
        input.is_some(),
        output,
        schemes,
    );
    let placeholders = path_placeholders(route.path);
    let object = input.as_ref().and_then(|root| resolve_object(root, types));
    let properties = object
        .as_ref()
        .and_then(|obj| obj.get("properties"))
        .and_then(Value::as_object);
    let required_set: Vec<&str> = object
        .as_ref()
        .and_then(|obj| obj.get("required"))
        .and_then(Value::as_array)
        .into_iter()
        .flatten()
        .filter_map(Value::as_str)
        .collect();
    let headers = operation["parameters"]
        .as_array()
        .cloned()
        .unwrap_or_default();
    let mut parameters = Vec::new();
    for name in &placeholders {
        let schema = properties
            .and_then(|props| props.get(*name))
            .map(non_null_schema)
            .unwrap_or_else(|| json!({ "type": "string" }));
        parameters.push(json!({
            "name": name,
            "in": "path",
            "required": true,
            "schema": schema,
        }));
    }
    let query_only = route.method == HttpMethod::Get
        || (route.method == HttpMethod::Delete
            && all_non_path_queryable(properties, &placeholders, types));
    if query_only {
        if let Some(props) = properties {
            for (field, prop) in props {
                if placeholders.contains(&field.as_str()) {
                    continue;
                }
                let (schema, nullable) = split_nullable(prop);
                let required = required_set.contains(&field.as_str()) && !nullable;
                parameters.push(json!({
                    "name": field,
                    "in": "query",
                    "required": required,
                    "schema": schema,
                }));
            }
        }
    } else if let Some(schema) = rest_body_schema(input, object, &placeholders) {
        operation["requestBody"] =
            json!({ "required": true, "content": { "application/json": { "schema": schema } } });
    }
    parameters.extend(headers);
    operation["parameters"] = Value::Array(parameters);
    operation
}

fn all_non_path_queryable(
    properties: Option<&Map<String, Value>>,
    placeholders: &[&str],
    types: &Map<String, Value>,
) -> bool {
    let Some(props) = properties else {
        return true;
    };
    props.iter().all(|(name, prop)| {
        placeholders.contains(&name.as_str()) || is_scalar_or_scalar_array(prop, types)
    })
}

fn is_scalar_or_scalar_array(prop: &Value, types: &Map<String, Value>) -> bool {
    let (stripped, _) = split_nullable(prop);
    let target = match ref_name(&stripped) {
        Some(name) => types
            .get(name)
            .map(|resolved| split_nullable(resolved).0)
            .unwrap_or(stripped),
        None => stripped,
    };
    match target.get("type").and_then(Value::as_str) {
        Some("string" | "integer" | "number" | "boolean") => true,
        Some("array") => target
            .get("items")
            .is_some_and(|items| is_scalar_or_scalar_array(items, types)),
        _ => false,
    }
}

fn rest_body_schema(
    raw_input: Option<Value>,
    resolved_object: Option<Value>,
    placeholders: &[&str],
) -> Option<Value> {
    if placeholders.is_empty() {
        return raw_input;
    }
    let mut object = resolved_object?.as_object()?.clone();
    let props = object.get_mut("properties")?.as_object_mut()?;
    for name in placeholders {
        props.remove(*name);
    }
    if props.is_empty() {
        return None;
    }
    if let Some(required) = object.get_mut("required").and_then(Value::as_array_mut) {
        required.retain(|item| {
            item.as_str()
                .is_none_or(|name| !placeholders.contains(&name))
        });
        if required.is_empty() {
            object.remove("required");
        }
    }
    Some(Value::Object(object))
}

fn resolve_object(root: &Value, types: &Map<String, Value>) -> Option<Value> {
    let named: BTreeMap<String, Value> = types
        .iter()
        .map(|(name, value)| (name.clone(), value.clone()))
        .collect();
    if let Some(merged) = merge_all_of(root, &named) {
        return Some(merged);
    }
    let (stripped, _) = split_nullable(root);
    match ref_name(&stripped) {
        Some(name) => types.get(name).cloned(),
        None => {
            let is_object = stripped.as_object().is_some_and(|obj| {
                obj.get("type").and_then(Value::as_str) == Some("object")
                    || obj.contains_key("properties")
            });
            is_object.then_some(stripped)
        }
    }
}

fn non_null_schema(prop: &Value) -> Value {
    split_nullable(prop).0
}

fn path_placeholders(path: &str) -> Vec<&str> {
    path.split('/')
        .filter_map(|segment| segment.strip_prefix('{')?.strip_suffix('}'))
        .collect()
}
