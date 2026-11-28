use super::{public_list, RPC_PREFIX};
use crate::procedure::description::{merge_all_of, ref_name, split_nullable};
use crate::procedure::{schema, HttpMethod, ProcedureDescriptor};
use axum::http::Method;
use kxed_core::command::{RouteInfo, RouteKind};
use kxed_core::is_reserved_http_path;
use serde_json::Value;
use std::collections::{BTreeMap, BTreeSet, HashMap};

/// 全部声明了 HTTP REST 路径的对外 procedure 产出的 `RouteInfo`（按路径与方法稳定排序，路由名即 procedure 名）。
pub fn rest_route_infos() -> Vec<RouteInfo> {
    let mut infos: Vec<RouteInfo> = public_list()
        .into_iter()
        .filter_map(|descriptor| {
            let route = descriptor.http?;
            Some(RouteInfo::http([route.method.into_axum()], route.path).named(descriptor.name))
        })
        .collect();
    infos.sort_by(|left, right| {
        left.path
            .cmp(&right.path)
            .then_with(|| left.name.cmp(&right.name))
    });
    infos
}

/// 核对应用 `Router` 路由与 procedure REST 路由之间没有同方法路径冲突、跨方法同位置参数名冲突或路由重名。
pub fn check_app_route_conflicts(app_routes: &[RouteInfo]) -> Result<(), String> {
    let mut app_by_method: HashMap<Method, matchit::Router<&str>> = HashMap::new();
    let mut app_any_method = matchit::Router::new();
    let mut app_names: HashMap<&str, &str> = HashMap::new();
    let mut app_shared_tree: matchit::Router<&str> = matchit::Router::new();
    let mut app_exact_paths: BTreeSet<&str> = BTreeSet::new();
    for existing in app_routes {
        if let Some(name) = existing.name.as_deref() {
            app_names.insert(name, existing.path.as_str());
        }
        if existing.kind != RouteKind::Http {
            continue;
        }
        if app_exact_paths.insert(existing.path.as_str()) {
            let _ = app_shared_tree.insert(existing.path.clone(), existing.path.as_str());
        }
        if existing.methods.is_empty() {
            let _ = app_any_method.insert(existing.path.clone(), existing.path.as_str());
        } else {
            for method in &existing.methods {
                let _ = app_by_method
                    .entry(method.clone())
                    .or_default()
                    .insert(existing.path.clone(), existing.path.as_str());
            }
        }
    }
    for descriptor in public_list() {
        let Some(route) = descriptor.http else {
            continue;
        };
        if let Some(app_path) = app_names.get(descriptor.name) {
            return Err(format!(
                "procedure `{}` ({}) shares its route name with an App::routes registration at `{app_path}`; rename one of them",
                descriptor.name, descriptor.source
            ));
        }
        let method = route.method.into_axum();
        let method_conflict = app_any_method
            .clone()
            .insert(route.path, descriptor.name)
            .err()
            .or_else(|| {
                app_by_method
                    .get(&method)
                    .cloned()
                    .and_then(|mut router| router.insert(route.path, descriptor.name).err())
            });
        if let Some(error) = method_conflict {
            return Err(format!(
                "procedure `{}` ({}) binds {} {}, which conflicts with an App::routes registration: {error}",
                descriptor.name,
                descriptor.source,
                route.method.as_str(),
                route.path
            ));
        }
        if !app_exact_paths.contains(route.path) {
            if let Err(error) = app_shared_tree.clone().insert(route.path, descriptor.name) {
                return Err(format!(
                    "procedure `{}` ({}) binds {} {}, whose path parameter names conflict with App::routes: {error}",
                    descriptor.name,
                    descriptor.source,
                    route.method.as_str(),
                    route.path
                ));
            }
        }
    }
    Ok(())
}

pub(super) fn check_http_routes<'a>(
    descriptors: impl Iterator<Item = &'a ProcedureDescriptor>,
) -> Result<(), String> {
    let mut by_method: BTreeMap<HttpMethod, matchit::Router<&'static str>> = BTreeMap::new();
    let mut unified_tree: matchit::Router<&'static str> = matchit::Router::new();
    let mut exact_paths: BTreeSet<&'static str> = BTreeSet::new();
    for descriptor in descriptors {
        let Some(route) = descriptor.http else {
            continue;
        };
        if descriptor.internal {
            return Err(format!(
                "procedure `{}` ({}) is internal and cannot bind HTTP route {} {}",
                descriptor.name,
                descriptor.source,
                route.method.as_str(),
                route.path
            ));
        }
        if route.path == RPC_PREFIX
            || route.path.starts_with("/_rpc/")
            || is_reserved_http_path(route.path)
            || route.path == "/stat"
        {
            return Err(format!(
                "procedure `{}` ({}) binds reserved path `{}`",
                descriptor.name, descriptor.source, route.path
            ));
        }
        if let Err(error) = by_method
            .entry(route.method)
            .or_default()
            .insert(route.path, descriptor.name)
        {
            return Err(format!(
                "procedure `{}` ({}) cannot bind {} {}: {error}",
                descriptor.name,
                descriptor.source,
                route.method.as_str(),
                route.path
            ));
        }
        if exact_paths.insert(route.path) {
            if let Err(error) = unified_tree.insert(route.path, descriptor.name) {
                return Err(format!(
                    "procedure `{}` ({}) binds {} {}, which conflicts with another procedure route on the same segment with a different parameter name: {error}",
                    descriptor.name,
                    descriptor.source,
                    route.method.as_str(),
                    route.path
                ));
            }
        }
    }
    Ok(())
}

pub(super) fn check_http_input_alignment(descriptor: &ProcedureDescriptor) -> Result<(), String> {
    let Some(route) = descriptor.http else {
        return Ok(());
    };
    let placeholders: Vec<&str> = route
        .path
        .split('/')
        .filter_map(|segment| segment.strip_prefix('{')?.strip_suffix('}'))
        .collect();
    let set = schema::normalize(&(descriptor.input)()).map_err(|reason| {
        format!(
            "procedure `{}` ({}): input schema {reason}",
            descriptor.name, descriptor.source
        )
    })?;
    let object = resolve_input_object(&set.root, &set.types);
    let properties = object
        .as_ref()
        .and_then(|obj| obj.get("properties"))
        .and_then(Value::as_object);
    for placeholder in &placeholders {
        let Some(prop) = properties.and_then(|props| props.get(*placeholder)) else {
            return Err(format!(
                "procedure `{}` ({}) binds `{}` with path parameter `{{{placeholder}}}`, which is not a top-level field of its input",
                descriptor.name, descriptor.source, route.path
            ));
        };
        if !is_scalar_schema(prop, &set.types) {
            return Err(format!(
                "procedure `{}` ({}) binds path parameter `{{{placeholder}}}` in `{}`, which must be a scalar field (string, integer, number or boolean)",
                descriptor.name, descriptor.source, route.path
            ));
        }
    }
    if route.method == HttpMethod::Get {
        if let Some(props) = properties {
            for (field, prop) in props {
                if placeholders.contains(&field.as_str()) {
                    continue;
                }
                if !is_query_decodable(prop, &set.types) {
                    return Err(format!(
                        "procedure `{}` ({}) binds `GET {}`, but input field `{field}` is a nested object or map that cannot be decoded from a URL query string; use scalar/array-of-scalar fields or call it over POST /_rpc/{}",
                        descriptor.name, descriptor.source, route.path, descriptor.name
                    ));
                }
            }
        }
    }
    Ok(())
}

fn resolve_input_object(root: &Value, types: &BTreeMap<String, Value>) -> Option<Value> {
    if let Some(merged) = merge_all_of(root, types) {
        return Some(merged);
    }
    let (stripped, _) = split_nullable(root);
    match ref_name(&stripped) {
        Some(name) => types.get(name).cloned(),
        None => Some(stripped),
    }
}

fn deref_schema(prop: &Value, types: &BTreeMap<String, Value>) -> Value {
    let (stripped, _) = split_nullable(prop);
    match ref_name(&stripped) {
        Some(name) => types
            .get(name)
            .map(|resolved| split_nullable(resolved).0)
            .unwrap_or(stripped),
        None => stripped,
    }
}

fn is_scalar_schema(prop: &Value, types: &BTreeMap<String, Value>) -> bool {
    let target = deref_schema(prop, types);
    matches!(
        target.get("type").and_then(Value::as_str),
        Some("string" | "integer" | "number" | "boolean")
    )
}

fn is_query_decodable(prop: &Value, types: &BTreeMap<String, Value>) -> bool {
    if is_scalar_schema(prop, types) {
        return true;
    }
    let target = deref_schema(prop, types);
    if target.get("type").and_then(Value::as_str) == Some("array") {
        return target
            .get("items")
            .is_some_and(|items| is_scalar_schema(items, types));
    }
    false
}
