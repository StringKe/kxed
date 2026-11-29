//! `Router::host_from_config` 的配置键合法性校验与配置值解析，支持空串/`null` 禁用与 `ConfigSection::defaults` 回退。

use super::host_dispatch::normalize_host_binding;
use kxed_core::{section_checks, ConfigRepository};
use serde_json::Value;

pub(super) fn validate_config_key(key: &str) -> Result<(), String> {
    if key.is_empty() {
        return Err("config key must not be empty".to_owned());
    }
    if key
        .bytes()
        .any(|byte| byte.is_ascii_whitespace() || byte.is_ascii_control())
    {
        return Err(format!(
            "config key {key:?} must not contain whitespace or control characters"
        ));
    }
    let valid = key.split('.').all(|segment| {
        !segment.is_empty()
            && segment
                .bytes()
                .all(|byte| byte.is_ascii_alphanumeric() || byte == b'_' || byte == b'-')
    });
    if !valid {
        return Err(format!(
            "config key {key:?} must be dot-separated non-empty segments, for example \"server.ingest_host\""
        ));
    }
    Ok(())
}

pub(super) fn resolve_config_host(
    repository: &ConfigRepository,
    config_key: &str,
) -> Result<Option<String>, String> {
    let present = repository
        .contains(config_key)
        .map_err(|error| format!("Router::host_from_config({config_key:?}): {error}"))?;
    if present {
        let value = repository
            .get::<Value>(config_key)
            .map_err(|error| format!("Router::host_from_config({config_key:?}): {error}"))?;
        return parse_config_host_value(config_key, &value);
    }
    if let Some(default) = default_config_value(config_key) {
        return parse_config_host_value(config_key, &default);
    }
    Err(format!(
        "Router::host_from_config({config_key:?}): config key {config_key:?} is not set (set a host name like \"ingest.example.com\", or \"\" to disable this host route group)"
    ))
}

fn parse_config_host_value(config_key: &str, value: &Value) -> Result<Option<String>, String> {
    match value {
        Value::Null => Ok(None),
        Value::String(text) if text.is_empty() => Ok(None),
        Value::String(text) => normalize_host_binding(text)
            .map(Some)
            .map_err(|reason| format!("Router::host_from_config({config_key:?}): {reason}")),
        other => Err(format!(
            "Router::host_from_config({config_key:?}) expected a host string or empty string to disable, got {}",
            value_kind(other)
        )),
    }
}

fn default_config_value(config_key: &str) -> Option<Value> {
    let mut matched: Option<(usize, Value)> = None;
    for check in section_checks() {
        let Some(rest) = config_key
            .strip_prefix(check.namespace)
            .and_then(|tail| tail.strip_prefix('.'))
        else {
            continue;
        };
        let depth = check.namespace.len();
        if matched.as_ref().is_some_and(|(best, _)| *best >= depth) {
            continue;
        }
        let defaults = (check.defaults)();
        if let Some(found) = lookup_path(&defaults, rest) {
            matched = Some((depth, found.clone()));
        }
    }
    matched.map(|(_, value)| value)
}

fn lookup_path<'a>(root: &'a Value, path: &str) -> Option<&'a Value> {
    let mut current = root;
    for segment in path.split('.') {
        current = current.as_object()?.get(segment)?;
    }
    Some(current)
}

fn value_kind(value: &Value) -> &'static str {
    match value {
        Value::Null => "null",
        Value::Bool(_) => "boolean",
        Value::Number(_) => "number",
        Value::String(_) => "string",
        Value::Array(_) => "array",
        Value::Object(_) => "object",
    }
}
