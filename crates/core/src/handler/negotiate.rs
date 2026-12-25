use crate::handler::AppErr;
use crate::http::StatusCode;
use crate::http::extract::FromRequestParts;
use crate::http::header::ACCEPT;
use crate::http::request::Parts;
use std::convert::Infallible;

/// 请求的 `Accept` 头，用 [`Accepts::negotiate`] 在服务端能提供的类型里选一个。
/// ```
/// use kxed_core::{Accepts, AppErr};
///
/// async fn report(accepts: Accepts) -> Result<&'static str, AppErr> {
///     match accepts.negotiate(&["application/json", "text/csv"])? {
///         "text/csv" => Ok("id,name\n"),
///         _ => Ok("[]"),
///     }
/// }
/// # let _ = kxed_core::http::Router::<()>::new().route("/", kxed_core::http::get(report));
/// ```
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Accepts(Option<String>);

struct Range<'a> {
    kind: &'a str,
    subtype: &'a str,
    quality: u16,
}

impl Range<'_> {
    fn parse(item: &str) -> Option<Range<'_>> {
        let mut parts = item.split(';');
        let (kind, subtype) = parts.next()?.trim().split_once('/')?;
        let quality = parts
            .filter_map(|parameter| parameter.trim().split_once('='))
            .find(|(name, _)| name.trim().eq_ignore_ascii_case("q"))
            .map_or(Some(1000), |(_, value)| millis(value.trim()))?;
        Some(Range {
            kind,
            subtype,
            quality,
        })
    }

    fn specificity(&self, offered: &str) -> Option<u8> {
        let (kind, subtype) = offered.split(';').next()?.trim().split_once('/')?;
        match (self.kind, self.subtype) {
            ("*", "*") => Some(0),
            (range, "*") if range.eq_ignore_ascii_case(kind) => Some(1),
            (range, name)
                if range.eq_ignore_ascii_case(kind) && name.eq_ignore_ascii_case(subtype) =>
            {
                Some(2)
            }
            _ => None,
        }
    }
}

fn millis(value: &str) -> Option<u16> {
    let quality: f32 = value.parse().ok()?;
    (0.0..=1.0)
        .contains(&quality)
        .then(|| (quality * 1000.0).round() as u16)
}

impl Accepts {
    /// 构造自己的 `Accept` 值，测试和不经 extractor 的调用点使用。
    pub fn new(header: Option<&str>) -> Self {
        Self(header.map(str::to_owned))
    }

    /// 在 `offered`（按服务端偏好排列）里选类型：每个类型取匹配它的最具体的 `Accept` 范围的 q 值，q 最大者胜出，q 相同取靠前的；`q=0` 表示不接受。
    /// 没有 `Accept` 头时取第一项；都不接受时返回 406 `not_acceptable`。
    pub fn negotiate<'a>(&self, offered: &[&'a str]) -> Result<&'a str, AppErr> {
        let Some(header) = self.0.as_deref().filter(|header| !header.trim().is_empty()) else {
            return offered.first().copied().ok_or_else(not_acceptable);
        };
        let ranges: Vec<Range> = header.split(',').filter_map(Range::parse).collect();
        let mut best: Option<(u16, &'a str)> = None;
        for &candidate in offered {
            let quality = ranges
                .iter()
                .filter_map(|range| {
                    range
                        .specificity(candidate)
                        .map(|rank| (rank, range.quality))
                })
                .max_by_key(|(rank, _)| *rank)
                .map_or(0, |(_, quality)| quality);
            if quality > 0 && best.is_none_or(|(top, _)| quality > top) {
                best = Some((quality, candidate));
            }
        }
        best.map(|(_, candidate)| candidate)
            .ok_or_else(not_acceptable)
    }
}

fn not_acceptable() -> AppErr {
    AppErr::new(StatusCode::NOT_ACCEPTABLE, "no acceptable representation")
        .with_code("not_acceptable")
}

impl<S: Send + Sync> FromRequestParts<S> for Accepts {
    type Rejection = Infallible;

    async fn from_request_parts(parts: &mut Parts, _state: &S) -> Result<Self, Infallible> {
        let header = parts
            .headers
            .get_all(ACCEPT)
            .iter()
            .filter_map(|value| value.to_str().ok())
            .collect::<Vec<_>>()
            .join(",");
        Ok(Self((!header.is_empty()).then_some(header)))
    }
}
