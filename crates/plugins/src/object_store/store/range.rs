//! `download` 与 `inline` 的单段 `Range` 判定。多段、语法不合法或 `If-Range` 不匹配时按 RFC 9110 忽略 `Range`，整段下发。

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

#[cfg(feature = "fuzz")]
pub mod fuzz_entry {
    //! fuzz target `object_range_header` 的入口：任意 `Range` 请求头都不 panic，206 的区间非空且落在对象之内。

    use super::{requested, Requested};
    use axum::http::{header, HeaderMap, HeaderValue};

    /// 前 8 字节是对象大小（小端），其余字节是 `Range` 请求头。
    pub fn range_header(data: &[u8]) -> bool {
        let Some((size, value)) = data.split_first_chunk::<8>() else {
            return false;
        };
        let size = u64::from_le_bytes(*size);
        let Ok(value) = HeaderValue::from_bytes(value) else {
            return false;
        };
        let mut request = HeaderMap::new();
        request.insert(header::RANGE, value);
        match requested(&request, size, None) {
            Requested::Part(range) => {
                assert!(
                    range.start < range.end && range.end <= size,
                    "{range:?} of {size}"
                );
                true
            }
            Requested::Unsatisfiable | Requested::Whole => false,
        }
    }

    pub fn seeds() -> Vec<Vec<u8>> {
        ["bytes=0-49", "bytes=-10", "bytes=90-", "bytes=0-1,5-6"]
            .into_iter()
            .map(|range| {
                let mut seed = 100u64.to_le_bytes().to_vec();
                seed.extend_from_slice(range.as_bytes());
                seed
            })
            .collect()
    }
}

#[cfg(test)]
mod tests {
    use super::{requested, Requested};
    use axum::http::{header, HeaderMap, HeaderValue};

    fn with(range: &'static str, if_range: Option<&'static str>) -> HeaderMap {
        let mut request = HeaderMap::new();
        request.insert(header::RANGE, HeaderValue::from_static(range));
        if let Some(tag) = if_range {
            request.insert(header::IF_RANGE, HeaderValue::from_static(tag));
        }
        request
    }

    #[test]
    fn a_single_range_is_clamped_to_the_object_and_anything_else_reads_it_whole() {
        let cases = [
            ("bytes=0-3", 10, Requested::Part(0..4)),
            ("bytes=4-", 10, Requested::Part(4..10)),
            ("bytes=8-100", 10, Requested::Part(8..10)),
            ("bytes=-3", 10, Requested::Part(7..10)),
            ("bytes=-30", 10, Requested::Part(0..10)),
            ("bytes=10-", 10, Requested::Unsatisfiable),
            ("bytes=0-", 0, Requested::Unsatisfiable),
            ("bytes=5-2", 10, Requested::Whole),
            ("bytes=0-1,4-5", 10, Requested::Whole),
            ("items=0-1", 10, Requested::Whole),
            ("bytes=x-1", 10, Requested::Whole),
        ];
        for (range, size, expected) in cases {
            assert_eq!(
                requested(&with(range, None), size, None),
                expected,
                "{range} of {size}"
            );
        }
        assert_eq!(requested(&HeaderMap::new(), 10, None), Requested::Whole);
    }

    #[test]
    fn if_range_keeps_the_range_only_for_the_same_strong_etag() {
        let tag = Some("\"v1\"");
        assert_eq!(
            requested(&with("bytes=0-3", Some("\"v1\"")), 10, tag),
            Requested::Part(0..4)
        );
        assert_eq!(
            requested(&with("bytes=0-3", Some("\"v0\"")), 10, tag),
            Requested::Whole
        );
        let weak = Some("W/\"v1\"");
        assert_eq!(
            requested(&with("bytes=0-3", Some("W/\"v1\"")), 10, weak),
            Requested::Whole
        );
        assert_eq!(
            requested(&with("bytes=0-3", Some("\"v1\"")), 10, None),
            Requested::Whole
        );
    }
}
