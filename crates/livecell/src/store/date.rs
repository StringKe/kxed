//! `$field.date [name, "YYYY-MM-DD", fallback?]`：日期时间字段在月历上选日只换日期部分。
//! 时刻取应用那一刻合并视图里的值，同一次渲染上先改时刻再选日不会被渲染时的时刻盖回；
//! 当前值没有成形的时刻时才用 `fallback`（页面展示的时刻），两者都没有时是 `00:00`。

use super::budget::{FieldLimit, Meter};
use super::merge::{base_at, CollectionBase};
use super::{get_path, write_path};
use serde_json::{json, Value};

const MIDNIGHT: &str = "00:00";

pub(super) fn pick(
    store: &mut Value,
    name: &str,
    params: &[Value],
    base: &CollectionBase<'_>,
    meter: &mut Meter<'_>,
) -> Result<(), FieldLimit> {
    let date = params.get(1).and_then(Value::as_str).unwrap_or_default();
    let segments: Vec<&str> = name.split('.').collect();
    let current = get_path(store, name).or_else(|| base_at(base.state(), store, &segments));
    let time = current
        .and_then(Value::as_str)
        .and_then(|value| value.split_once('T'))
        .map(|(_, time)| time)
        .filter(|time| is_clock(time))
        .or_else(|| {
            params
                .get(2)
                .and_then(Value::as_str)
                .filter(|time| is_clock(time))
        })
        .unwrap_or(MIDNIGHT)
        .to_string();
    write_path(store, name, json!(format!("{date}T{time}")), meter)
}

/// 参数只接受 `YYYY-MM-DD` 形状；日历合法性属于字段校验，这里只挡住拼不成日期时间的值。
pub(super) fn is_date(text: &str) -> bool {
    let bytes = text.as_bytes();
    bytes.len() == 10
        && bytes.iter().enumerate().all(|(at, byte)| match at {
            4 | 7 => *byte == b'-',
            _ => byte.is_ascii_digit(),
        })
}

fn is_clock(time: &str) -> bool {
    time.len() >= 5 && time.as_bytes()[2] == b':'
}
