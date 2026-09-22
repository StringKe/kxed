//! 内存数据源的取值、比较与匹配规则。列闭包、筛选与排序看到的是同一套路径规则，
//! 筛选路径与列路径因此可以写同一个字符串。

use crate::table::query::SortDirection;
use serde_json::Value;
use std::cmp::Ordering;

/// 数组筛选值表示「取值属于这个集合」，其余按 JSON 值相等判断；
/// URL 解码已经按 defaults 的形状对齐过类型，这里不再做二次转换。
pub(super) fn filter_matches(actual: Option<&Value>, expected: &Value) -> bool {
    match expected {
        Value::Array(options) => {
            options.is_empty() || actual.is_some_and(|value| options.contains(value))
        }
        _ => actual == Some(expected),
    }
}

pub(super) fn order(
    left: Option<&Value>,
    right: Option<&Value>,
    direction: SortDirection,
) -> Ordering {
    let ordering = compare(left, right);
    match direction {
        SortDirection::Ascending => ordering,
        SortDirection::Descending => ordering.reverse(),
    }
}

/// 缺席的取值排在最前，同类按自然序，跨类按 Null < Bool < Number < String < Array < Object。
fn compare(left: Option<&Value>, right: Option<&Value>) -> Ordering {
    match (left, right) {
        (None, None) => Ordering::Equal,
        (None, Some(_)) => Ordering::Less,
        (Some(_), None) => Ordering::Greater,
        (Some(left), Some(right)) => compare_values(left, right),
    }
}

fn compare_values(left: &Value, right: &Value) -> Ordering {
    match (left, right) {
        (Value::Bool(left), Value::Bool(right)) => left.cmp(right),
        (Value::Number(left), Value::Number(right)) => left
            .as_f64()
            .unwrap_or_default()
            .total_cmp(&right.as_f64().unwrap_or_default()),
        (Value::String(left), Value::String(right)) => left
            .to_lowercase()
            .cmp(&right.to_lowercase())
            .then_with(|| left.cmp(right)),
        _ => rank(left).cmp(&rank(right)),
    }
}

fn rank(value: &Value) -> u8 {
    match value {
        Value::Null => 0,
        Value::Bool(_) => 1,
        Value::Number(_) => 2,
        Value::String(_) => 3,
        Value::Array(_) => 4,
        Value::Object(_) => 5,
    }
}

pub(super) fn scalars(row: &Value) -> impl Iterator<Item = String> + '_ {
    row.as_object()
        .into_iter()
        .flat_map(|fields| fields.values())
        .filter(|value| !value.is_object() && !value.is_array())
        .map(scalar_text)
}

pub(super) fn scalar_text(value: &Value) -> String {
    match value {
        Value::String(text) => text.clone(),
        Value::Null => String::new(),
        other => other.to_string(),
    }
}

/// 记录内路径求值：先整键命中，再按点路径逐段下钻，数组段用序号。
pub(super) fn value_at<'a>(record: &'a Value, path: &str) -> Option<&'a Value> {
    if let Value::Object(fields) = record {
        if let Some(value) = fields.get(path) {
            return Some(value);
        }
    }
    path.split('.')
        .try_fold(record, |value, segment| match value {
            Value::Object(fields) => fields.get(segment),
            Value::Array(items) => segment
                .parse::<usize>()
                .ok()
                .and_then(|index| items.get(index)),
            _ => None,
        })
}
