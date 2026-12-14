//! 内存数据源的扩展扁平筛选与结构化高级条件求值。

use super::order::{filter_matches, scalar_text, value_at};
use crate::sdui::table::query::{FilterCondition, FilterMatch, FilterOp};
use jiff::civil::{Date, DateTime};
use jiff::tz::Offset;
use jiff::Timestamp;
use serde_json::Value;
use std::cmp::Ordering;

pub(super) fn flat_filter_matches(row: &Value, name: &str, expected: &Value) -> bool {
    if let Some(actual) = value_at(row, name) {
        return filter_matches(Some(actual), expected);
    }
    for suffix in [
        "_from",
        "_to",
        "_min",
        "_max",
        "_prefix",
        "_contains",
        "_ne",
        "_null",
    ] {
        if let Some(base) = name.strip_suffix(suffix) {
            let actual = value_at(row, base);
            return match suffix {
                "_from" => date_bound_matches(actual, expected, true),
                "_to" => date_bound_matches(actual, expected, false),
                "_min" => numeric_bound_matches(actual, expected, true),
                "_max" => numeric_bound_matches(actual, expected, false),
                "_prefix" => prefix_matches(actual, expected),
                "_contains" => contains_matches(actual, expected),
                "_ne" => ne_matches(actual, expected),
                "_null" => null_matches(actual, expected),
                _ => unreachable!(),
            };
        }
    }
    filter_matches(None, expected)
}

pub(super) fn conditions_match(
    row: &Value,
    conditions: &[&FilterCondition],
    filter_match: FilterMatch,
) -> bool {
    if conditions.is_empty() {
        return true;
    }
    match filter_match {
        FilterMatch::All => conditions.iter().all(|cond| condition_matches(row, cond)),
        FilterMatch::Any => conditions.iter().any(|cond| condition_matches(row, cond)),
    }
}

pub(super) fn condition_matches(row: &Value, cond: &FilterCondition) -> bool {
    let actual = value_at(row, &cond.field);
    match cond.op {
        FilterOp::Eq => cond
            .value
            .as_ref()
            .is_some_and(|expected| values_eq(actual, expected)),
        FilterOp::Ne => cond
            .value
            .as_ref()
            .is_some_and(|expected| ne_matches(actual, expected)),
        FilterOp::In => cond
            .value
            .as_ref()
            .is_some_and(|expected| in_matches(actual, expected, false)),
        FilterOp::NotIn => cond
            .value
            .as_ref()
            .is_some_and(|expected| in_matches(actual, expected, true)),
        FilterOp::Gt | FilterOp::Gte | FilterOp::Lt | FilterOp::Lte => cond
            .value
            .as_ref()
            .is_some_and(|expected| order_matches(actual, cond.op, expected)),
        FilterOp::Between => {
            if cond.value.is_none() && cond.value_to.is_none() {
                return false;
            }
            cond.value
                .as_ref()
                .is_none_or(|from| order_matches(actual, FilterOp::Gte, from))
                && cond
                    .value_to
                    .as_ref()
                    .is_none_or(|to| order_matches(actual, FilterOp::Lte, to))
        }
        FilterOp::Prefix => cond
            .value
            .as_ref()
            .is_some_and(|expected| prefix_matches(actual, expected)),
        FilterOp::Contains => cond
            .value
            .as_ref()
            .is_some_and(|expected| contains_matches(actual, expected)),
        FilterOp::IsNull => actual.is_none_or(Value::is_null),
        FilterOp::IsNotNull => actual.is_some_and(|val| !val.is_null()),
    }
}

fn values_eq(actual: Option<&Value>, expected: &Value) -> bool {
    if expected.is_null() {
        return actual.is_none_or(Value::is_null);
    }
    let Some(actual) = actual else {
        return false;
    };
    if let (Some(left), Some(right)) = (as_f64(actual), as_f64(expected)) {
        return compare_num(actual, expected, left, right) == Ordering::Equal;
    }
    actual == expected
}

fn ne_matches(actual: Option<&Value>, expected: &Value) -> bool {
    if expected.is_null() {
        return actual.is_some_and(|val| !val.is_null());
    }
    actual.is_some_and(|val| !val.is_null() && !values_eq(Some(val), expected))
}

fn in_matches(actual: Option<&Value>, expected: &Value, negated: bool) -> bool {
    let options = match expected {
        Value::Array(items) => items.as_slice(),
        single => std::slice::from_ref(single),
    };
    if options.is_empty() {
        return negated;
    }
    let matched = options.iter().any(|item| values_eq(actual, item));
    if negated {
        actual.is_some_and(|val| !val.is_null()) && !matched
    } else {
        matched
    }
}

fn numeric_bound_matches(actual: Option<&Value>, expected: &Value, is_min: bool) -> bool {
    let Some(actual) = actual else {
        return false;
    };
    let (Some(left), Some(right)) = (as_f64(actual), parse_f64_or_text(expected)) else {
        return false;
    };
    let ord = left.total_cmp(&right);
    if is_min {
        ord != Ordering::Less
    } else {
        ord != Ordering::Greater
    }
}

fn date_bound_matches(actual: Option<&Value>, expected: &Value, is_from: bool) -> bool {
    let Some(expected_str) = expected.as_str().map(str::trim) else {
        return false;
    };
    if expected_str.is_empty() {
        return true;
    }
    let Some(actual_val) = actual.filter(|v| !v.is_null()) else {
        return false;
    };
    let actual_str = scalar_text(actual_val);
    if let Ok(date) = expected_str.parse::<Date>() {
        let Ok(next_date) = date.tomorrow() else {
            return false;
        };
        if let Some(ts) = parse_timestamp(&actual_str) {
            let boundary = if is_from { date } else { next_date };
            let Ok(bound_ts) = Offset::UTC.to_timestamp(boundary.at(0, 0, 0, 0)) else {
                return false;
            };
            return if is_from {
                ts >= bound_ts
            } else {
                ts < bound_ts
            };
        }
        if let Ok(actual_date) = actual_str.trim().parse::<Date>() {
            return if is_from {
                actual_date >= date
            } else {
                actual_date < next_date
            };
        }
        if let Ok(actual_dt) = parse_naive_dt(&actual_str) {
            return if is_from {
                actual_dt >= date.at(0, 0, 0, 0)
            } else {
                actual_dt < next_date.at(0, 0, 0, 0)
            };
        }
        return false;
    }
    if let (Some(actual_ts), Some(expected_ts)) = (
        parse_timestamp_or_utc_midnight(&actual_str),
        parse_timestamp(expected_str),
    ) {
        return if is_from {
            actual_ts >= expected_ts
        } else {
            actual_ts <= expected_ts
        };
    }
    false
}

fn order_matches(actual: Option<&Value>, op: FilterOp, expected: &Value) -> bool {
    let Some(actual_val) = actual.filter(|v| !v.is_null()) else {
        return false;
    };
    if let (Some(left), Some(right)) = (as_f64(actual_val), parse_f64_or_text(expected)) {
        let ord = left.total_cmp(&right);
        return match_ordering(ord, op);
    }
    if let (Some(actual_str), Some(expected_str)) = (actual_val.as_str(), expected.as_str()) {
        let expected_trimmed = expected_str.trim();
        if let Ok(date) = expected_trimmed.parse::<Date>() {
            if let Some(ts) = parse_timestamp(actual_str) {
                if let (Ok(start), Ok(end)) = (
                    Offset::UTC.to_timestamp(date.at(0, 0, 0, 0)),
                    date.tomorrow()
                        .ok()
                        .map(|next| Offset::UTC.to_timestamp(next.at(0, 0, 0, 0)))
                        .transpose(),
                ) {
                    return match (op, end) {
                        (FilterOp::Gte, _) => ts >= start,
                        (FilterOp::Lt, _) => ts < start,
                        (FilterOp::Gt, Some(end)) => ts >= end,
                        (FilterOp::Lte, Some(end)) => ts < end,
                        _ => false,
                    };
                }
            }
        }
        if let (Some(left), Some(right)) = (
            parse_timestamp_or_utc_midnight(actual_str),
            parse_timestamp_or_utc_midnight(expected_trimmed),
        ) {
            return match_ordering(left.cmp(&right), op);
        }
        return match_ordering(actual_str.cmp(expected_trimmed), op);
    }
    false
}

fn match_ordering(ord: Ordering, op: FilterOp) -> bool {
    match op {
        FilterOp::Gt => ord == Ordering::Greater,
        FilterOp::Gte => ord != Ordering::Less,
        FilterOp::Lt => ord == Ordering::Less,
        FilterOp::Lte => ord != Ordering::Greater,
        _ => false,
    }
}

fn prefix_matches(actual: Option<&Value>, expected: &Value) -> bool {
    let Some(needle) = expected.as_str() else {
        return false;
    };
    if needle.is_empty() {
        return true;
    }
    actual
        .filter(|v| !v.is_null())
        .is_some_and(|val| scalar_text(val).to_lowercase().starts_with(&needle.to_lowercase()))
}

fn contains_matches(actual: Option<&Value>, expected: &Value) -> bool {
    let Some(needle) = expected.as_str() else {
        return false;
    };
    if needle.is_empty() {
        return true;
    }
    actual
        .filter(|v| !v.is_null())
        .is_some_and(|val| scalar_text(val).to_lowercase().contains(&needle.to_lowercase()))
}

fn null_matches(actual: Option<&Value>, expected: &Value) -> bool {
    let is_null = match expected {
        Value::Bool(flag) => *flag,
        Value::String(text) => match text.trim().to_ascii_lowercase().as_str() {
            "true" | "1" => true,
            "false" | "0" => false,
            _ => return false,
        },
        _ => return false,
    };
    if is_null {
        actual.is_none_or(Value::is_null)
    } else {
        actual.is_some_and(|v| !v.is_null())
    }
}

fn as_f64(value: &Value) -> Option<f64> {
    value.as_f64()
}

fn parse_f64_or_text(value: &Value) -> Option<f64> {
    match value {
        Value::Number(num) => num.as_f64(),
        Value::String(text) => text.trim().parse::<f64>().ok().filter(|n| n.is_finite()),
        _ => None,
    }
}

fn compare_num(actual: &Value, expected: &Value, left: f64, right: f64) -> Ordering {
    if let (Some(a), Some(b)) = (actual.as_i64(), expected.as_i64()) {
        return a.cmp(&b);
    }
    left.total_cmp(&right)
}

fn parse_timestamp(text: &str) -> Option<Timestamp> {
    let trimmed = text.trim();
    if trimmed.is_empty() {
        return None;
    }
    let normalized = if trimmed.contains(' ') && !trimmed.contains('T') {
        trimmed.replacen(' ', "T", 1)
    } else {
        trimmed.to_owned()
    };
    normalized.parse::<Timestamp>().ok()
}

fn parse_timestamp_or_utc_midnight(text: &str) -> Option<Timestamp> {
    if let Some(ts) = parse_timestamp(text) {
        return Some(ts);
    }
    if let Ok(dt) = parse_naive_dt(text) {
        return Offset::UTC.to_timestamp(dt).ok();
    }
    if let Ok(date) = text.trim().parse::<Date>() {
        return Offset::UTC.to_timestamp(date.at(0, 0, 0, 0)).ok();
    }
    None
}

fn parse_naive_dt(text: &str) -> Result<DateTime, jiff::Error> {
    text.trim().replace(' ', "T").parse::<DateTime>()
}
