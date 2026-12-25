//! `ServeDir` 流式文件体与路径解码、条件头与编码协商辅助。

use bytes::{Bytes, BytesMut};
use http_body::{Body as HttpBody, Frame, SizeHint};
use kxed_core::http::header::{
    ACCEPT_ENCODING, CONTENT_ENCODING, ETAG, IF_MODIFIED_SINCE, LAST_MODIFIED, LOCATION, VARY,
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

pub(super) fn mtime_etag(len: u64, modified: Option<SystemTime>) -> HeaderValue {
    let secs = modified
        .and_then(|t| t.duration_since(UNIX_EPOCH).ok())
        .map_or(0, |d| d.as_secs());
    let tag = format!("W/\"{len:x}-{secs:x}\"");
    HeaderValue::from_str(&tag).expect("hex etag is valid")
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

pub(super) fn parse_accept_encodings(headers: &HeaderMap) -> Vec<String> {
    let mut out = Vec::new();
    for val in headers.get_all(ACCEPT_ENCODING) {
        let Ok(text) = val.to_str() else {
            continue;
        };
        for item in text.split(',') {
            let mut parts = item.trim().split(';');
            let Some(token) = parts.next().map(|s| s.trim().to_ascii_lowercase()) else {
                continue;
            };
            let zero_q = parts.any(|p| {
                p.trim()
                    .split_once('=')
                    .is_some_and(|(k, v)| k.trim().eq_ignore_ascii_case("q") && v.trim() == "0")
            });
            if !zero_q && !token.is_empty() {
                out.push(token);
            }
        }
    }
    out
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
