//! `Accept-Encoding` 内容协商与 RFC 9110 qvalue 解析。

use crate::server::CompressionSettings;
use kxed_core::http::header::ACCEPT_ENCODING;
use kxed_core::http::{HeaderMap, HeaderValue};

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(super) enum Encoding {
    Zstd,
    Br,
    Gzip,
}

impl Encoding {
    pub(super) const fn header_value(self) -> HeaderValue {
        match self {
            Self::Zstd => HeaderValue::from_static("zstd"),
            Self::Br => HeaderValue::from_static("br"),
            Self::Gzip => HeaderValue::from_static("gzip"),
        }
    }

    /// 同等 q 值优先级：zstd > br > gzip（对齐旧 tower-http 行为）。
    const fn priority(self) -> u8 {
        match self {
            Self::Zstd => 3,
            Self::Br => 2,
            Self::Gzip => 1,
        }
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(super) enum Negotiation {
    Compress(Encoding),
    Identity,
    NotAcceptable,
}

pub(super) fn negotiate_encoding(
    headers: &HeaderMap,
    settings: &CompressionSettings,
) -> Negotiation {
    if headers.get(ACCEPT_ENCODING).is_none() {
        return Negotiation::Identity;
    }
    let mut zstd_q: Option<u16> = None;
    let mut br_q: Option<u16> = None;
    let mut gzip_q: Option<u16> = None;
    let mut identity_q: Option<u16> = None;
    let mut wildcard_q: Option<u16> = None;

    for value in headers.get_all(ACCEPT_ENCODING) {
        let Ok(text) = value.to_str() else {
            continue;
        };
        for item in text.split(',') {
            let mut parts = item.trim().split(';');
            let Some(token) = parts.next().map(|s| s.trim().to_ascii_lowercase()) else {
                continue;
            };
            if token.is_empty() {
                continue;
            }
            let Some(q) = parse_q_value(parts) else {
                continue;
            };
            match token.as_str() {
                "zstd" => zstd_q = Some(q),
                "br" => br_q = Some(q),
                "gzip" | "x-gzip" => gzip_q = Some(q),
                "identity" => identity_q = Some(q),
                "*" => wildcard_q = Some(q),
                _ => {}
            }
        }
    }

    let candidates = [
        (
            Encoding::Zstd,
            if settings.zstd {
                zstd_q.or(wildcard_q).unwrap_or(0)
            } else {
                0
            },
        ),
        (
            Encoding::Br,
            if settings.br {
                br_q.or(wildcard_q).unwrap_or(0)
            } else {
                0
            },
        ),
        (
            Encoding::Gzip,
            if settings.gzip {
                gzip_q.or(wildcard_q).unwrap_or(0)
            } else {
                0
            },
        ),
    ];

    let best = candidates
        .into_iter()
        .filter(|(_, q)| *q > 0)
        .max_by_key(|(enc, q)| (*q, enc.priority()));

    let identity_effective = identity_q.or(wildcard_q);
    match best {
        Some((enc, q)) => {
            if identity_q.is_some_and(|iq| iq > q) {
                Negotiation::Identity
            } else {
                Negotiation::Compress(enc)
            }
        }
        None => {
            if identity_effective == Some(0) {
                Negotiation::NotAcceptable
            } else {
                Negotiation::Identity
            }
        }
    }
}

fn parse_q_value<'a>(params: impl Iterator<Item = &'a str>) -> Option<u16> {
    for param in params {
        let Some((k, v)) = param.trim().split_once('=') else {
            continue;
        };
        if k.trim().eq_ignore_ascii_case("q") {
            return parse_q_number(v.trim());
        }
    }
    Some(1000)
}

/// 按 RFC 9110 §12.4.2 解析 qvalue（0.000..=1.000，最多三位小数）。
fn parse_q_number(raw: &str) -> Option<u16> {
    let mut chars = raw.chars();
    let mut value = match chars.next() {
        Some('0') => 0_u16,
        Some('1') => 1000_u16,
        _ => return None,
    };
    match chars.next() {
        None => return Some(value),
        Some('.') => {}
        _ => return None,
    }
    let mut factor = 100_u16;
    for ch in chars {
        let digit = ch.to_digit(10)? as u16;
        if factor == 0 {
            return None;
        }
        value = value.saturating_add(digit * factor);
        factor /= 10;
    }
    (value <= 1000).then_some(value)
}
