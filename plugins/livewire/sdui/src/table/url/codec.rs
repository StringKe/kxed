//! query string 的字符编码与筛选值的形状回解。URL 上只有字符串，筛选值回解成 bool、
//! 数字还是数组由 defaults 里那一维的 JSON 形状决定。

use percent_encoding::{percent_decode_str, utf8_percent_encode, AsciiSet, NON_ALPHANUMERIC};
use serde_json::Value;
use std::collections::BTreeMap;

/// query 分量里只保留 URL 无需转义的四个符号，其余一律 percent 编码，
/// `&`、`=`、`+` 与空格因此不会把一个值拆成两段。
const QUERY_ESCAPE: &AsciiSet = &NON_ALPHANUMERIC
    .remove(b'-')
    .remove(b'.')
    .remove(b'_')
    .remove(b'~');

/// 按 shape 的 JSON 形状回解一个筛选值。形状缺席时按字符串收下，解不出目标形状时返回 None，
/// 由调用方清掉这一维而不是塞进一个错类型。wire 事件与 URL 走同一条回解路径，
/// 同一个控件状态因此不会因为来路不同而产生两种筛选值。
pub(crate) fn decode_filter_value(raw: &str, shape: Option<&Value>) -> Option<Value> {
    if raw.is_empty() {
        return None;
    }
    match shape {
        Some(Value::Bool(_)) => Some(Value::Bool(is_truthy(raw))),
        Some(Value::Number(_)) => decode_number(raw),
        Some(Value::Array(items)) => Some(decode_array(raw, items.first())),
        Some(Value::Object(_)) => serde_json::from_str::<Value>(raw)
            .ok()
            .filter(Value::is_object),
        _ => Some(Value::String(raw.to_string())),
    }
}

/// 数组筛选值的元素形状。多选控件回传的是字符串数组，逐个元素按它回解。
pub(crate) fn element_shape(shape: Option<&Value>) -> Option<&Value> {
    shape
        .and_then(Value::as_array)
        .and_then(|items| items.first())
}

fn decode_number(raw: &str) -> Option<Value> {
    if let Ok(number) = raw.parse::<i64>() {
        return Some(Value::from(number));
    }
    serde_json::from_str::<Value>(raw)
        .ok()
        .filter(Value::is_number)
}

fn decode_array(raw: &str, shape: Option<&Value>) -> Value {
    Value::Array(
        raw.split(',')
            .filter_map(|item| decode_filter_value(item.trim(), shape))
            .collect(),
    )
}

pub(crate) fn encode_filter_value(value: &Value) -> String {
    match value {
        Value::Null => String::new(),
        Value::String(text) => text.clone(),
        Value::Array(items) => items
            .iter()
            .map(encode_filter_value)
            .collect::<Vec<_>>()
            .join(","),
        other => other.to_string(),
    }
}

fn is_truthy(raw: &str) -> bool {
    matches!(raw, "1" | "on") || raw.eq_ignore_ascii_case("true") || raw.eq_ignore_ascii_case("yes")
}

pub(crate) fn pair(key: &str, value: &str) -> String {
    format!("{}={}", encode_component(key), encode_component(value))
}

fn encode_component(raw: &str) -> String {
    utf8_percent_encode(raw, QUERY_ESCAPE).to_string()
}

/// 表单编码里 `+` 是空格，必须先还原再 percent 解码，否则 `%2B` 会被一并改写。
pub(crate) fn decode_component(raw: &str) -> String {
    let spaced = raw.replace('+', " ");
    percent_decode_str(&spaced).decode_utf8_lossy().into_owned()
}

/// 重复键取最后一个：BTreeMap 的 insert 覆盖前值，浏览器与手写 URL 的行为一致。
pub(crate) fn parse_pairs(query: &str) -> BTreeMap<String, String> {
    let mut pairs = BTreeMap::new();
    for segment in raw_pairs(query) {
        let (key, value) = segment.split_once('=').unwrap_or((segment, ""));
        pairs.insert(decode_component(key), decode_component(value));
    }
    pairs
}

pub(crate) fn raw_pairs(query: &str) -> impl Iterator<Item = &str> + '_ {
    query
        .trim_start_matches('?')
        .split('&')
        .filter(|segment| !segment.is_empty())
}

pub(crate) fn key_of(segment: &str) -> &str {
    segment.split_once('=').map_or(segment, |(key, _)| key)
}
