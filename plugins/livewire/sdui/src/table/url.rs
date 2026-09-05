//! 查询状态与 URL query string 的双向转换。可分享、可回退、可粘贴的状态进 URL，
//! 表格因此在浏览器前进后退与换进程重挂之后仍然停在同一页。

use super::query::{SortDirection, TableQuery, TableSort};
use percent_encoding::{percent_decode_str, utf8_percent_encode, AsciiSet, NON_ALPHANUMERIC};
use serde_json::Value;
use std::collections::{BTreeMap, BTreeSet};

/// query 分量里只保留 URL 无需转义的四个符号，其余一律 percent 编码，
/// `&`、`=`、`+` 与空格因此不会把一个值拆成两段。
const QUERY_ESCAPE: &AsciiSet = &NON_ALPHANUMERIC
    .remove(b'-')
    .remove(b'.')
    .remove(b'_')
    .remove(b'~');

pub const KEY_SEARCH: &str = "search";
pub const KEY_SORT: &str = "sort";
pub const KEY_DIRECTION: &str = "dir";
pub const KEY_PAGE: &str = "page";
pub const KEY_PER_PAGE: &str = "per_page";

/// 筛选键的命名空间。有了它，名叫 `page` 的筛选也不会顶掉页码键。
pub const FILTER_PREFIX: &str = "f_";

/// 一张表在 URL 里占用的键。多张表同页时用表名做前缀隔开，
/// 表名必须是 URL 与 field path 都安全的普通标识符。
#[derive(Clone, Debug)]
pub struct TableUrl {
    table: String,
    prefix: String,
}

impl TableUrl {
    pub fn new(table: impl Into<String>) -> Self {
        let table = table.into();
        let prefix = if table.is_empty() {
            String::new()
        } else {
            format!("{table}_")
        };
        Self { table, prefix }
    }

    pub fn table(&self) -> &str {
        &self.table
    }

    /// 本表某个键的完整名字，例如 `users_page`。
    pub fn key(&self, name: &str) -> String {
        format!("{}{}", self.prefix, name)
    }

    /// 本表某个筛选的完整名字，例如 `users_f_status`。
    pub fn filter_key(&self, name: &str) -> String {
        format!("{}{}{}", self.prefix, FILTER_PREFIX, name)
    }

    /// 从 query string 重建查询：缺席的键沿用 defaults，筛选值按 defaults 的
    /// JSON 形状回解，空串表示清除。
    pub fn decode(&self, query: &str, defaults: &TableQuery) -> TableQuery {
        let pairs = parse_pairs(query);
        let mut result = defaults.clone();
        if let Some(per_page) = pairs.get(&self.key(KEY_PER_PAGE)) {
            if let Ok(per_page) = per_page.parse::<u32>() {
                result.set_per_page(per_page);
            }
        }
        if let Some(search) = pairs.get(&self.key(KEY_SEARCH)) {
            result.set_search(search.clone());
        }
        if let Some(column) = pairs.get(&self.key(KEY_SORT)) {
            result.set_sort(self.decode_sort(column, &pairs));
        }
        self.decode_filters(&pairs, defaults, &mut result);
        result.set_page(self.decode_page(&pairs, defaults));
        result
    }

    /// 把本表的查询写回 query string：其他表与未知键按原顺序原样保留，
    /// 等于 defaults 的键不出现，被清掉的默认筛选写成空串。
    pub fn encode(&self, existing: &str, query: &TableQuery, defaults: &TableQuery) -> String {
        let mut parts: Vec<String> = raw_pairs(existing)
            .filter(|segment| !self.owns(&decode_component(key_of(segment))))
            .map(|segment| segment.to_string())
            .collect();
        parts.extend(self.own_pairs(query, defaults));
        parts.join("&")
    }

    fn owns(&self, key: &str) -> bool {
        let Some(name) = key.strip_prefix(self.prefix.as_str()) else {
            return false;
        };
        matches!(
            name,
            KEY_SEARCH | KEY_SORT | KEY_DIRECTION | KEY_PAGE | KEY_PER_PAGE
        ) || name.starts_with(FILTER_PREFIX)
    }

    fn filter_name<'a>(&self, key: &'a str) -> Option<&'a str> {
        key.strip_prefix(self.prefix.as_str())?
            .strip_prefix(FILTER_PREFIX)
    }

    fn decode_sort(&self, column: &str, pairs: &BTreeMap<String, String>) -> Option<TableSort> {
        if column.is_empty() {
            return None;
        }
        let direction = pairs
            .get(&self.key(KEY_DIRECTION))
            .map(String::as_str)
            .and_then(SortDirection::parse)
            .unwrap_or(SortDirection::Ascending);
        Some(TableSort::new(column, direction))
    }

    fn decode_page(&self, pairs: &BTreeMap<String, String>, defaults: &TableQuery) -> u32 {
        pairs
            .get(&self.key(KEY_PAGE))
            .and_then(|raw| raw.parse::<u32>().ok())
            .unwrap_or_else(|| defaults.page())
    }

    fn decode_filters(
        &self,
        pairs: &BTreeMap<String, String>,
        defaults: &TableQuery,
        result: &mut TableQuery,
    ) {
        let mut names: BTreeSet<&str> = defaults.filters().keys().map(String::as_str).collect();
        names.extend(pairs.keys().filter_map(|key| self.filter_name(key)));
        for name in names {
            let Some(raw) = pairs.get(&self.filter_key(name)) else {
                continue;
            };
            match decode_filter_value(raw, defaults.filter(name)) {
                Some(value) => result.set_filter(name, value),
                None => result.clear_filter(name),
            }
        }
    }

    fn own_pairs(&self, query: &TableQuery, defaults: &TableQuery) -> Vec<String> {
        let mut pairs = Vec::new();
        if query.search() != defaults.search() {
            pairs.push(pair(&self.key(KEY_SEARCH), query.search()));
        }
        if query.sort() != defaults.sort() {
            match query.sort() {
                Some(sort) => {
                    pairs.push(pair(&self.key(KEY_SORT), sort.column()));
                    pairs.push(pair(&self.key(KEY_DIRECTION), sort.direction().as_str()));
                }
                None => pairs.push(pair(&self.key(KEY_SORT), "")),
            }
        }
        if query.per_page() != defaults.per_page() {
            pairs.push(pair(&self.key(KEY_PER_PAGE), &query.per_page().to_string()));
        }
        pairs.extend(self.filter_pairs(query, defaults));
        if query.page() != defaults.page() {
            pairs.push(pair(&self.key(KEY_PAGE), &query.page().to_string()));
        }
        pairs
    }

    fn filter_pairs(&self, query: &TableQuery, defaults: &TableQuery) -> Vec<String> {
        let mut pairs = Vec::new();
        for (name, value) in query.filters() {
            if defaults.filter(name) != Some(value) {
                pairs.push(pair(&self.filter_key(name), &encode_filter_value(value)));
            }
        }
        for name in defaults.filters().keys() {
            if query.filter(name).is_none() {
                pairs.push(pair(&self.filter_key(name), ""));
            }
        }
        pairs
    }
}

/// 按 defaults 的 JSON 形状回解筛选值。形状缺席时按字符串收下，
/// 解不出目标形状时返回 None，由调用方清掉这一维而不是塞进一个错类型。
fn decode_filter_value(raw: &str, shape: Option<&Value>) -> Option<Value> {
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

fn encode_filter_value(value: &Value) -> String {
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

fn pair(key: &str, value: &str) -> String {
    format!("{}={}", encode_component(key), encode_component(value))
}

fn encode_component(raw: &str) -> String {
    utf8_percent_encode(raw, QUERY_ESCAPE).to_string()
}

/// 表单编码里 `+` 是空格，必须先还原再 percent 解码，否则 `%2B` 会被一并改写。
fn decode_component(raw: &str) -> String {
    let spaced = raw.replace('+', " ");
    percent_decode_str(&spaced).decode_utf8_lossy().into_owned()
}

/// 重复键取最后一个：BTreeMap 的 insert 覆盖前值，浏览器与手写 URL 的行为一致。
fn parse_pairs(query: &str) -> BTreeMap<String, String> {
    let mut pairs = BTreeMap::new();
    for segment in raw_pairs(query) {
        let (key, value) = segment.split_once('=').unwrap_or((segment, ""));
        pairs.insert(decode_component(key), decode_component(value));
    }
    pairs
}

fn raw_pairs(query: &str) -> impl Iterator<Item = &str> + '_ {
    query
        .trim_start_matches('?')
        .split('&')
        .filter(|segment| !segment.is_empty())
}

fn key_of(segment: &str) -> &str {
    segment.split_once('=').map_or(segment, |(key, _)| key)
}
