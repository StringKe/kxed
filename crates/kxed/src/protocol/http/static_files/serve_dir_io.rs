//! `ServeDir` 流式文件体与路径解码、RFC 9110 条件头与编码协商辅助。

use super::spa_etag::matches_if_none_match;
use bytes::{Bytes, BytesMut};
use http_body::{Body as HttpBody, Frame, SizeHint};
use kxed_core::http::header::{
    ACCEPT_ENCODING, CONTENT_ENCODING, ETAG, IF_MATCH, IF_MODIFIED_SINCE, IF_NONE_MATCH,
    IF_UNMODIFIED_SINCE, LAST_MODIFIED, LOCATION, VARY,
};
use kxed_core::http::response::IntoResponse;
use kxed_core::http::{BoxError, HeaderMap, HeaderValue, Response, StatusCode};
use std::path::PathBuf;
use std::pin::Pin;
use std::task::{Context, Poll};
use std::time::{SystemTime, UNIX_EPOCH};
use tokio::fs::File;
use tokio::io::{AsyncRead, ReadBuf};

const FILE_CHUNK_SIZE: usize = 16 * 1024;

pub(super) struct FileStreamBody {
    pub(super) file: File,
    pub(super) remaining: u64,
}

impl HttpBody for FileStreamBody {
    type Data = Bytes;
    type Error = BoxError;

    fn poll_frame(
        mut self: Pin<&mut Self>,
        cx: &mut Context<'_>,
    ) -> Poll<Option<Result<Frame<Self::Data>, Self::Error>>> {
        if self.remaining == 0 {
            return Poll::Ready(None);
        }
        let to_read = (self.remaining as usize).min(FILE_CHUNK_SIZE);
        let mut buf = BytesMut::with_capacity(to_read);
        buf.resize(to_read, 0);
        let mut read_buf = ReadBuf::new(&mut buf);
        match Pin::new(&mut self.file).poll_read(cx, &mut read_buf) {
            Poll::Pending => Poll::Pending,
            Poll::Ready(Err(err)) => {
                self.remaining = 0;
                Poll::Ready(Some(Err(Box::new(err))))
            }
            Poll::Ready(Ok(())) => {
                let n = read_buf.filled().len();
                if n == 0 {
                    self.remaining = 0;
                    Poll::Ready(None)
                } else {
                    self.remaining = self.remaining.saturating_sub(n as u64);
                    buf.truncate(n);
                    Poll::Ready(Some(Ok(Frame::data(buf.freeze()))))
                }
            }
        }
    }

    fn size_hint(&self) -> SizeHint {
        SizeHint::with_exact(self.remaining)
    }
}

pub(super) fn apply_common_headers(
    headers: &mut HeaderMap,
    etag: &HeaderValue,
    modified: Option<SystemTime>,
    content_encoding: Option<&'static str>,
    vary_encoding: bool,
) {
    headers.insert(ETAG, etag.clone());
    if let Some(mtime) = modified
        && let Ok(val) = HeaderValue::from_str(&httpdate::fmt_http_date(mtime))
    {
        headers.insert(LAST_MODIFIED, val);
    }
    if let Some(enc) = content_encoding {
        headers.insert(CONTENT_ENCODING, HeaderValue::from_static(enc));
    }
    if vary_encoding {
        headers.append(VARY, HeaderValue::from_static("accept-encoding"));
    }
}

pub(super) fn directory_redirect(
    prefix: Option<&str>,
    raw_path: &str,
    query: Option<&str>,
) -> Response {
    let base = match prefix {
        Some(p) if p != "/" => format!("{}{raw_path}/", p.trim_end_matches('/')),
        _ => format!("{raw_path}/"),
    };
    let location = match query {
        Some(q) if !q.is_empty() => format!("{base}?{q}"),
        _ => base,
    };
    match HeaderValue::from_str(&location) {
        Ok(val) => {
            let mut res = StatusCode::TEMPORARY_REDIRECT.into_response();
            res.headers_mut().insert(LOCATION, val);
            res
        }
        Err(_) => StatusCode::NOT_FOUND.into_response(),
    }
}

/// 纳秒级强 ETag（`"{len:x}-{secs:x}-{nanos:x}"`），避免同秒内文件回滚或更新误判 304。
pub(super) fn mtime_etag(len: u64, modified: Option<SystemTime>) -> HeaderValue {
    let (secs, nanos) = modified
        .and_then(|t| t.duration_since(UNIX_EPOCH).ok())
        .map_or((0, 0), |d| (d.as_secs(), d.subsec_nanos()));
    let tag = format!("\"{len:x}-{secs:x}-{nanos:x}\"");
    HeaderValue::from_str(&tag).expect("hex etag is valid")
}

/// 按 RFC 9110 §13.2.2 顺序评估条件请求头：`If-Match`（否则 `If-Unmodified-Since`）失败返回 412，
/// `If-None-Match`（存在时不回退 `If-Modified-Since`）或 `If-Modified-Since` 命中返回 304。
pub(super) fn evaluate_preconditions(
    headers: &HeaderMap,
    etag: &HeaderValue,
    modified: Option<SystemTime>,
) -> Option<StatusCode> {
    if headers.contains_key(IF_MATCH) {
        if !matches_if_match_strong(headers, etag) {
            return Some(StatusCode::PRECONDITION_FAILED);
        }
    } else if headers.contains_key(IF_UNMODIFIED_SINCE)
        && fails_if_unmodified_since(headers, modified)
    {
        return Some(StatusCode::PRECONDITION_FAILED);
    }

    if headers.contains_key(IF_NONE_MATCH) {
        if matches_if_none_match(headers, etag) {
            return Some(StatusCode::NOT_MODIFIED);
        }
        return None;
    }

    if is_not_modified_since(headers, modified) {
        return Some(StatusCode::NOT_MODIFIED);
    }

    None
}

fn matches_if_match_strong(headers: &HeaderMap, etag: &HeaderValue) -> bool {
    let Ok(ours) = etag.to_str() else {
        return false;
    };
    if ours.starts_with("W/") {
        return false;
    }
    headers
        .get_all(IF_MATCH)
        .iter()
        .filter_map(|v| v.to_str().ok())
        .flat_map(|v| v.split(','))
        .map(str::trim)
        .any(|candidate| candidate == "*" || (!candidate.starts_with("W/") && candidate == ours))
}

fn fails_if_unmodified_since(headers: &HeaderMap, modified: Option<SystemTime>) -> bool {
    let Some(since) = headers
        .get(IF_UNMODIFIED_SINCE)
        .and_then(|v| v.to_str().ok())
        .and_then(|s| httpdate::parse_http_date(s).ok())
    else {
        return false;
    };
    let Some(mtime) = modified else {
        return true;
    };
    let mtime_secs = mtime.duration_since(UNIX_EPOCH).ok().map(|d| d.as_secs());
    let since_secs = since.duration_since(UNIX_EPOCH).ok().map(|d| d.as_secs());
    !matches!((mtime_secs, since_secs), (Some(m), Some(s)) if m <= s)
}

pub(super) fn is_not_modified_since(headers: &HeaderMap, modified: Option<SystemTime>) -> bool {
    let Some(mtime) = modified else {
        return false;
    };
    let Some(since) = headers
        .get(IF_MODIFIED_SINCE)
        .and_then(|v| v.to_str().ok())
        .and_then(|s| httpdate::parse_http_date(s).ok())
    else {
        return false;
    };
    let mtime_secs = mtime.duration_since(UNIX_EPOCH).ok().map(|d| d.as_secs());
    let since_secs = since.duration_since(UNIX_EPOCH).ok().map(|d| d.as_secs());
    matches!((mtime_secs, since_secs), (Some(m), Some(s)) if m <= s)
}

/// 解析 `Accept-Encoding` 并按数值 `q` 降序（同 q 时 zstd > br > gzip）返回允许尝试的预压缩编码。
/// `q=0` / `q=0.0` 视为显式拒绝，即使存在 `*` 也不会选中。
pub(super) fn negotiated_precompressed_encodings(
    headers: &HeaderMap,
    allow_br: bool,
    allow_zstd: bool,
    allow_gzip: bool,
) -> Vec<(&'static str, &'static str)> {
    let mut zstd_q: Option<u16> = None;
    let mut br_q: Option<u16> = None;
    let mut gzip_q: Option<u16> = None;
    let mut wildcard_q: Option<u16> = None;

    for val in headers.get_all(ACCEPT_ENCODING) {
        let Ok(text) = val.to_str() else {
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
                "*" => wildcard_q = Some(q),
                _ => {}
            }
        }
    }

    let mut ranked: Vec<(u16, u8, &'static str, &'static str)> = Vec::with_capacity(3);
    if allow_zstd {
        let q = zstd_q.or(wildcard_q).unwrap_or(0);
        if q > 0 {
            ranked.push((q, 3, "zstd", ".zst"));
        }
    }
    if allow_br {
        let q = br_q.or(wildcard_q).unwrap_or(0);
        if q > 0 {
            ranked.push((q, 2, "br", ".br"));
        }
    }
    if allow_gzip {
        let q = gzip_q.or(wildcard_q).unwrap_or(0);
        if q > 0 {
            ranked.push((q, 1, "gzip", ".gz"));
        }
    }
    ranked.sort_by(|a, b| b.0.cmp(&a.0).then_with(|| b.1.cmp(&a.1)));
    ranked
        .into_iter()
        .map(|(_, _, enc, ext)| (enc, ext))
        .collect()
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

pub(super) fn decode_path(raw_path: &str) -> Option<PathBuf> {
    let trimmed = raw_path.trim_start_matches('/');
    let mut out = PathBuf::new();
    for seg in trimmed.split('/') {
        if seg.is_empty() {
            continue;
        }
        let decoded = percent_decode(seg)?;
        if decoded == "."
            || decoded == ".."
            || decoded.contains('/')
            || decoded.contains('\\')
            || decoded.contains('\0')
        {
            return None;
        }
        out.push(decoded);
    }
    Some(out)
}

fn percent_decode(input: &str) -> Option<String> {
    let bytes = input.as_bytes();
    let mut out = Vec::with_capacity(bytes.len());
    let mut i = 0;
    while i < bytes.len() {
        if bytes[i] == b'%' {
            if i + 2 >= bytes.len() {
                return None;
            }
            let hi = hex_val(bytes[i + 1])?;
            let lo = hex_val(bytes[i + 2])?;
            out.push((hi << 4) | lo);
            i += 3;
        } else {
            out.push(bytes[i]);
            i += 1;
        }
    }
    String::from_utf8(out).ok()
}

fn hex_val(b: u8) -> Option<u8> {
    match b {
        b'0'..=b'9' => Some(b - b'0'),
        b'a'..=b'f' => Some(b - b'a' + 10),
        b'A'..=b'F' => Some(b - b'A' + 10),
        _ => None,
    }
}
