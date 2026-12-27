//! 内存数据源的扁平筛选与固定后缀求值（`_from` / `_to` / `_min` / `_max` / `_prefix` / `_contains` / `_ne` / `_null`）。

use super::filter_parse::{
    as_f64, compare_num, parse_f64_or_text, parse_naive_dt, parse_timestamp,
    parse_timestamp_or_utc_midnight,
};
use super::order::{filter_matches, scalar_eq, scalar_text, value_at};
use jiff::civil::Date;
use jiff::tz::Offset;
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
    scalar_eq(actual, expected)
}

fn ne_matches(actual: Option<&Value>, expected: &Value) -> bool {
    if expected.is_null() {
        return actual.is_some_and(|val| !val.is_null());
    }
    actual.is_some_and(|val| !val.is_null() && !values_eq(Some(val), expected))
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

fn prefix_matches(actual: Option<&Value>, expected: &Value) -> bool {
    let Some(needle) = expected.as_str() else {
        return false;
    };
    if needle.is_empty() {
        return true;
    }
    actual.filter(|v| !v.is_null()).is_some_and(|val| {
        scalar_text(val)
            .to_lowercase()
            .starts_with(&needle.to_lowercase())
    })
}

fn contains_matches(actual: Option<&Value>, expected: &Value) -> bool {
    let Some(needle) = expected.as_str() else {
        return false;
    };
    if needle.is_empty() {
        return true;
    }
    actual.filter(|v| !v.is_null()).is_some_and(|val| {
        scalar_text(val)
            .to_lowercase()
            .contains(&needle.to_lowercase())
    })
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
