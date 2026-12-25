//! 单段 `Range` 判定：多段、语法不合法或 `If-Range` 不匹配时按 RFC 9110 忽略 `Range`，整段下发。

use kxed_core::http::range::{RangeError, parse_single_range};
use kxed_core::http::{HeaderMap, header};
use std::ops::Range;

#[derive(Debug, PartialEq, Eq)]
pub(crate) enum Requested {
    Whole,
    Part(Range<u64>),
    Unsatisfiable,
}

/// `e_tag` 是响应里下发的 ETag；弱 ETag 不参与 `If-Range` 的强比较。
pub(crate) fn requested(request: &HeaderMap, size: u64, e_tag: Option<&str>) -> Requested {
    let Some(value) = request
        .get(header::RANGE)
        .and_then(|value| value.to_str().ok())
    else {
        return Requested::Whole;
    };
    if let Some(condition) = request.get(header::IF_RANGE) {
        let strong = e_tag.filter(|tag| !tag.starts_with("W/"));
        if strong.map(str::as_bytes) != Some(condition.as_bytes()) {
            return Requested::Whole;
        }
    }
    match parse_single_range(value, size) {
        Ok(range) => Requested::Part(range.start..range.end + 1),
        Err(RangeError::InvalidSyntax) => Requested::Whole,
        Err(RangeError::Unsatisfiable) => Requested::Unsatisfiable,
    }
}
