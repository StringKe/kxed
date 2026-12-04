use crate::search::{Filter, FilterValue, Sort, SortOrder};
use serde_json::Value;
use std::cmp::Ordering;
use std::ops::Bound;

/// 数组字段任一元素满足即命中，与常见搜索引擎对多值字段的语义一致。
pub(super) fn matches(document: &Value, filter: &Filter) -> bool {
    match document.get(filter.field()) {
        Some(Value::Array(items)) => items.iter().any(|candidate| matches_one(candidate, filter)),
        Some(value) => matches_one(value, filter),
        None => false,
    }
}

fn matches_one(candidate: &Value, filter: &Filter) -> bool {
    match filter {
        Filter::Eq(_, value) => compare(candidate, value) == Some(Ordering::Equal),
        Filter::In(_, values) => values
            .iter()
            .any(|value| compare(candidate, value) == Some(Ordering::Equal)),
        Filter::Range { lower, upper, .. } => above(candidate, lower) && below(candidate, upper),
    }
}

fn above(candidate: &Value, bound: &Bound<FilterValue>) -> bool {
    match bound {
        Bound::Included(value) => matches!(
            compare(candidate, value),
            Some(Ordering::Greater | Ordering::Equal)
        ),
        Bound::Excluded(value) => compare(candidate, value) == Some(Ordering::Greater),
        Bound::Unbounded => true,
    }
}

fn below(candidate: &Value, bound: &Bound<FilterValue>) -> bool {
    match bound {
        Bound::Included(value) => matches!(
            compare(candidate, value),
            Some(Ordering::Less | Ordering::Equal)
        ),
        Bound::Excluded(value) => compare(candidate, value) == Some(Ordering::Less),
        Bound::Unbounded => true,
    }
}

fn compare(candidate: &Value, value: &FilterValue) -> Option<Ordering> {
    match (candidate, value) {
        (Value::Number(number), FilterValue::Int(expected)) => match number.as_i64() {
            Some(actual) => Some(actual.cmp(expected)),
            None => number.as_f64()?.partial_cmp(&(*expected as f64)),
        },
        (Value::Number(number), FilterValue::Float(expected)) => {
            number.as_f64()?.partial_cmp(expected)
        }
        (Value::String(actual), FilterValue::Text(expected)) => Some(actual.as_str().cmp(expected)),
        (Value::Bool(actual), FilterValue::Bool(expected)) => Some(actual.cmp(expected)),
        _ => None,
    }
}

/// 缺少排序字段的文档无论升降序都排在最后。
pub(super) fn by_sorts(left: &Value, right: &Value, sorts: &[Sort]) -> Ordering {
    for sort in sorts {
        let ordering = match (left.get(&sort.field), right.get(&sort.field)) {
            (Some(left), Some(right)) => {
                let ordering = compare_values(left, right);
                match sort.order {
                    SortOrder::Asc => ordering,
                    SortOrder::Desc => ordering.reverse(),
                }
            }
            (Some(_), None) => Ordering::Less,
            (None, Some(_)) => Ordering::Greater,
            (None, None) => Ordering::Equal,
        };
        if ordering != Ordering::Equal {
            return ordering;
        }
    }
    Ordering::Equal
}

/// 两个 key 都是整数时按数值比较，与数据库按整数主键排序的结果一致。
pub(super) fn by_parsed_key(
    left_int: Option<i64>,
    left: &str,
    right_int: Option<i64>,
    right: &str,
) -> Ordering {
    match (left_int, right_int) {
        (Some(left), Some(right)) => left.cmp(&right),
        _ => left.cmp(right),
    }
}

pub(super) fn compare_values(left: &Value, right: &Value) -> Ordering {
    match (left, right) {
        (Value::Number(left), Value::Number(right)) => match (left.as_i64(), right.as_i64()) {
            (Some(left), Some(right)) => left.cmp(&right),
            _ => left
                .as_f64()
                .partial_cmp(&right.as_f64())
                .unwrap_or(Ordering::Equal),
        },
        (Value::String(left), Value::String(right)) => left.cmp(right),
        (Value::Bool(left), Value::Bool(right)) => left.cmp(right),
        _ => Ordering::Equal,
    }
}
