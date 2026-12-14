//! 内存筛选求值的数值与时间解析辅助函数。

use jiff::civil::{Date, DateTime};
use jiff::tz::Offset;
use jiff::Timestamp;
use serde_json::Value;
use std::cmp::Ordering;

pub(super) fn as_f64(value: &Value) -> Option<f64> {
    value.as_f64()
}

pub(super) fn parse_f64_or_text(value: &Value) -> Option<f64> {
    match value {
        Value::Number(num) => num.as_f64(),
        Value::String(text) => text.trim().parse::<f64>().ok().filter(|n| n.is_finite()),
        _ => None,
    }
}

pub(super) fn compare_num(actual: &Value, expected: &Value, left: f64, right: f64) -> Ordering {
    if let (Some(a), Some(b)) = (actual.as_i64(), expected.as_i64()) {
        return a.cmp(&b);
    }
    left.total_cmp(&right)
}

pub(super) fn parse_timestamp(text: &str) -> Option<Timestamp> {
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

pub(super) fn parse_timestamp_or_utc_midnight(text: &str) -> Option<Timestamp> {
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

pub(super) fn parse_naive_dt(text: &str) -> Result<DateTime, jiff::Error> {
    text.trim().replace(' ', "T").parse::<DateTime>()
}
