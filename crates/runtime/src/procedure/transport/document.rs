//! `GET /_rpc/_describe` 与 `./app rpc describe` 用同一份文档：对外 procedure 的描述与 `api_version`，不含 role、permission 与 `can` 的值，外部 adapter 不泄漏内部授权名。

use crate::procedure::description::is_wide_int64;
use crate::procedure::registry::{plugin_builtins_active, public_list_with};
use crate::procedure::{error_codes, public_list, schema, ProcedureDescriptor, ProcedureLayers};
use serde_json::{json, Value};
use std::collections::BTreeMap;

/// 对外 procedure 按名字排序，结果稳定可比；`errors` 是全部登记的错误码，客户端生成器据此产出错误码枚举。
pub fn describe(api_version: u32, layers: Option<&ProcedureLayers>) -> Value {
    describe_with(api_version, layers, plugin_builtins_active())
}

/// 按显式 `plugin_builtins` 开关生成描述文档，避免未启用内置账户表时导出 `auth.login` 与 `auth.login_two_factor`。
pub(crate) fn describe_with(
    api_version: u32,
    layers: Option<&ProcedureLayers>,
    plugin_builtins: bool,
) -> Value {
    let procedures: Vec<Value> = public_list_with(plugin_builtins)
        .into_iter()
        .map(|descriptor| {
            let mut view = descriptor.public_view(layers);
            if let Some(patched) = view.as_object_mut() {
                patched.insert("input".to_owned(), normalized(descriptor.input));
                patched.insert("output".to_owned(), normalized(descriptor.output));
            }
            view
        })
        .collect();
    json!({ "api_version": api_version, "procedures": procedures, "errors": error_codes() })
}

/// schema 的规范化结果：`{ "root": .., "types": { 名字: schema } }`，生成器只读这一份。
fn normalized(source: fn() -> Value) -> Value {
    match schema::normalize(&source()) {
        Ok(set) => json!({ "root": set.root, "types": set.types }),
        Err(reason) => json!({ "error": reason }),
    }
}

/// 已注册的对外 procedure 名，按名字排序。
pub(crate) fn names() -> Vec<&'static str> {
    public_list()
        .into_iter()
        .map(|descriptor| descriptor.name)
        .collect()
}

/// 启动期核对：每个对外 procedure 的 schema 都能规范化，且跨 procedure 合并后同名类型只有一种定义。
/// 客户端生成器读 `_describe` 时按同一规则合并，冲突留到那时才报就晚了。
pub fn validate() -> Result<(), String> {
    validate_with(plugin_builtins_active())
}

pub(crate) fn validate_with(plugin_builtins: bool) -> Result<(), String> {
    let mut seen: BTreeMap<String, (&'static str, Value)> = BTreeMap::new();
    for descriptor in public_list_with(plugin_builtins) {
        for (kind, source) in [("input", descriptor.input), ("output", descriptor.output)] {
            let set = schema::normalize(&source()).map_err(|reason| {
                format!("procedure `{}`: {kind} schema {reason}", descriptor.name)
            })?;
            for (type_name, definition) in set.types {
                match seen.get(&type_name) {
                    Some((owner, existing)) if *existing != definition => {
                        return Err(format!(
                            "type `{type_name}` has two different definitions (in `{owner}` and `{}`); give one of them #[schema(as = ..)]",
                            descriptor.name
                        ));
                    }
                    Some(_) => {}
                    None => {
                        seen.insert(type_name, (descriptor.name, definition));
                    }
                }
            }
        }
    }
    Ok(())
}

/// input 与 output 里没有上界、或上界超过 2^53 - 1 的 int64 字段路径，写成 `input.<路径>` 与 `output.<路径>`，根本身是 int64 时只写 `input` 或 `output`。
/// `ProcedurePlugin::build` 逐条写 warn，`rpc list` 的 `int64_fields` 列取条数；JS 客户端读响应里的 u64 一样丢精度。
pub fn wide_integers(descriptor: &ProcedureDescriptor) -> Vec<String> {
    let mut found = Vec::new();
    for (direction, source) in [("input", descriptor.input), ("output", descriptor.output)] {
        let Ok(set) = schema::normalize(&source()) else {
            continue;
        };
        let mut paths = Vec::new();
        walk(&set.root, "", &set, &mut Vec::new(), &mut paths);
        paths.sort();
        paths.dedup();
        found.extend(paths.into_iter().map(|path| match path.as_str() {
            "<root>" => direction.to_owned(),
            _ => format!("{direction}.{path}"),
        }));
    }
    found
}

/// 从根经 `$ref` 走到全部可达类型；`entered` 是当前路径上已展开的类型，递归类型（树）不会无限展开。
fn walk<'a>(
    value: &'a Value,
    path: &str,
    set: &'a schema::SchemaSet,
    entered: &mut Vec<&'a str>,
    found: &mut Vec<String>,
) {
    match value {
        Value::Object(entries) => {
            if let Some(reference) = entries.get("$ref").and_then(Value::as_str) {
                if let Some((name, target)) = reference
                    .strip_prefix("#/components/schemas/")
                    .and_then(|name| set.types.get_key_value(name))
                {
                    if !entered.contains(&name.as_str()) {
                        entered.push(name);
                        walk(target, path, set, entered, found);
                        entered.pop();
                    }
                }
                return;
            }
            if is_wide_int64(value) {
                found.push(if path.is_empty() { "<root>" } else { path }.to_owned());
            }
            for (key, nested) in entries {
                if matches!(
                    key.as_str(),
                    "items" | "oneOf" | "anyOf" | "allOf" | "additionalProperties"
                ) {
                    walk(nested, path, set, entered, found);
                }
            }
            if let Some(properties) = entries.get("properties").and_then(Value::as_object) {
                for (name, nested) in properties {
                    let child = if path.is_empty() {
                        name.clone()
                    } else {
                        format!("{path}.{name}")
                    };
                    walk(nested, &child, set, entered, found);
                }
            }
        }
        Value::Array(items) => {
            for item in items {
                walk(item, path, set, entered, found);
            }
        }
        _ => {}
    }
}

#[cfg(test)]
mod tests {
    use super::describe;

    #[test]
    fn the_document_lists_public_names_only_and_never_the_access_values() {
        let document = describe(3, None);
        assert_eq!(document["api_version"], 3);
        let listed = document["procedures"].as_array().unwrap();
        for entry in listed {
            assert!(entry.get("access").is_none());
            assert!(entry.get("layers").is_none());
        }
        let names: Vec<&str> = listed
            .iter()
            .filter_map(|entry| entry["name"].as_str())
            .collect();
        let mut sorted = names.clone();
        sorted.sort_unstable();
        assert_eq!(names, sorted);
    }
}
