//! 单段 `Range` 判定：多段、语法不合法或 `If-Range` 不匹配时按 RFC 9110 忽略 `Range`，整段下发。

use axum::http::{header, HeaderMap};
use http_range_header::{EndPosition, StartPosition};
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
    let Ok(parsed) = http_range_header::parse_range_header(value) else {
        return Requested::Whole;
    };
    let [range] = parsed.ranges.as_slice() else {
        return Requested::Whole;
    };
    let (start, end) = match (range.start, range.end) {
        (StartPosition::Index(first), EndPosition::LastByte) => (first, size),
        (StartPosition::FromLast(length), _) => (size.saturating_sub(length), size),
        (StartPosition::Index(first), EndPosition::Index(last)) => {
            if first > last {
                return Requested::Whole;
            }
            (first, last.saturating_add(1).min(size))
        }
    };
    if start >= size {
        return Requested::Unsatisfiable;
    }
    Requested::Part(start..end)
}
