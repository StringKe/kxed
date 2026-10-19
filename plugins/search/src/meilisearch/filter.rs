use crate::{Filter, FilterValue, Sort, SortOrder};
use std::ops::Bound;

/// 把 scope 过滤与业务过滤合并成一个 Meilisearch filter 表达式；两者都为空时返回 `None`，
/// 调用方据此省略请求体里的 `filter` 字段。
pub(super) fn expression<'a>(filters: impl Iterator<Item = &'a Filter>) -> Option<String> {
    let clauses: Vec<String> = filters.map(clause).collect();
    if clauses.is_empty() {
        None
    } else {
        Some(clauses.join(" AND "))
    }
}

fn clause(filter: &Filter) -> String {
    match filter {
        Filter::Eq(field, value) => format!("{field} = {}", literal(value)),
        Filter::In(field, values) => {
            let items: Vec<String> = values.iter().map(literal).collect();
            format!("{field} IN [{}]", items.join(", "))
        }
        Filter::Range {
            field,
            lower,
            upper,
        } => range_clause(field, lower, upper),
    }
}

fn range_clause(field: &str, lower: &Bound<FilterValue>, upper: &Bound<FilterValue>) -> String {
    let mut parts = Vec::with_capacity(2);
    match lower {
        Bound::Included(value) => parts.push(format!("{field} >= {}", literal(value))),
        Bound::Excluded(value) => parts.push(format!("{field} > {}", literal(value))),
        Bound::Unbounded => {}
    }
    match upper {
        Bound::Included(value) => parts.push(format!("{field} <= {}", literal(value))),
        Bound::Excluded(value) => parts.push(format!("{field} < {}", literal(value))),
        Bound::Unbounded => {}
    }
    if parts.is_empty() {
        format!("{field} EXISTS")
    } else {
        format!("({})", parts.join(" AND "))
    }
}

fn literal(value: &FilterValue) -> String {
    match value {
        FilterValue::Bool(value) => value.to_string(),
        FilterValue::Int(value) => value.to_string(),
        FilterValue::Float(value) => value.to_string(),
        FilterValue::Text(text) => quote(text),
    }
}

/// Meilisearch filter 表达式自身的转义层，发生在 JSON 序列化之前：反斜杠先加倍，
/// 分隔用的双引号也要转义。JSON 层的转义由 serde_json 序列化请求体时另外处理，
/// 两层叠加后 Meilisearch 端才能还原出原始字符（v1.4.0 起的行为，见官方 changelog）。
pub(crate) fn quote(text: &str) -> String {
    let mut escaped = String::with_capacity(text.len() + 2);
    escaped.push('"');
    for character in text.chars() {
        match character {
            '\\' => escaped.push_str("\\\\"),
            '"' => escaped.push_str("\\\""),
            _ => escaped.push(character),
        }
    }
    escaped.push('"');
    escaped
}

pub(super) fn sorts(sorts: &[Sort]) -> Vec<String> {
    sorts
        .iter()
        .map(|sort| {
            let direction = match sort.order {
                SortOrder::Asc => "asc",
                SortOrder::Desc => "desc",
            };
            format!("{}:{direction}", sort.field)
        })
        .collect()
}
