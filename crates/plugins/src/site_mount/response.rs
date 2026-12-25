use crate::site_mount::cache::sha256_hex;
use crate::site_mount::range::{Requested, requested};
use bytes::Bytes;
use kxed_core::http::header::{
    ACCEPT_RANGES, CACHE_CONTROL, CONTENT_LENGTH, CONTENT_RANGE, CONTENT_TYPE, ETAG, IF_NONE_MATCH,
    X_CONTENT_TYPE_OPTIONS,
};
use kxed_core::http::response::Response;
use kxed_core::http::{Body, HeaderMap, HeaderValue, Method, StatusCode};

const LONG_CACHE_CONTROL: &str = "public, max-age=31536000, immutable";
const SHORT_CACHE_CONTROL: &str = "no-cache";

/// 生成静态产物响应：`assets/` 下的哈希资源长缓存，其余 `no-cache`；ETag 是完整 sha256；支持 HEAD、If-None-Match 与单段 Range。
pub(crate) fn respond_static(
    method: &Method,
    request_headers: &HeaderMap,
    rel: &str,
    bytes: Bytes,
    base_status: StatusCode,
) -> Response {
    let digest = sha256_hex(&bytes);
    let etag_text = format!("\"{digest}\"");
    let etag = HeaderValue::from_str(&etag_text).expect("hex ETag is a valid header value");
    let cache_control = if base_status == StatusCode::OK && rel.starts_with("assets/") {
        LONG_CACHE_CONTROL
    } else {
        SHORT_CACHE_CONTROL
    };
    if base_status == StatusCode::OK && matches_if_none_match(request_headers, &etag_text) {
        let mut response = Response::new(Body::empty());
        *response.status_mut() = StatusCode::NOT_MODIFIED;
        let headers = response.headers_mut();
        headers.insert(ETAG, etag);
        headers.insert(CACHE_CONTROL, HeaderValue::from_static(cache_control));
        return response;
    }
    let size = bytes.len() as u64;
    let range = if base_status == StatusCode::OK {
        requested(request_headers, size, Some(etag_text.as_str()))
    } else {
        Requested::Whole
    };
    let mut response = Response::new(Body::empty());
    let status = match &range {
        Requested::Unsatisfiable => StatusCode::RANGE_NOT_SATISFIABLE,
        Requested::Part(_) => StatusCode::PARTIAL_CONTENT,
        Requested::Whole => base_status,
    };
    *response.status_mut() = status;
    let (content_range, content_length) = match range {
        Requested::Unsatisfiable => (Some(format!("bytes */{size}")), 0),
        Requested::Part(range) => {
            let length = range.end - range.start;
            if method != Method::HEAD {
                *response.body_mut() =
                    Body::from(bytes.slice(range.start as usize..range.end as usize));
            }
            (
                Some(format!("bytes {}-{}/{size}", range.start, range.end - 1)),
                length,
            )
        }
        Requested::Whole => {
            if method != Method::HEAD {
                *response.body_mut() = Body::from(bytes);
            }
            (None, size)
        }
    };
    let headers = response.headers_mut();
    headers.insert(ETAG, etag);
    headers.insert(CACHE_CONTROL, HeaderValue::from_static(cache_control));
    headers.insert(X_CONTENT_TYPE_OPTIONS, HeaderValue::from_static("nosniff"));
    if status != StatusCode::RANGE_NOT_SATISFIABLE {
        headers.insert(
            CONTENT_TYPE,
            HeaderValue::from_static(content_type_for(rel)),
        );
        headers.insert(ACCEPT_RANGES, HeaderValue::from_static("bytes"));
    }
    if let Some(range) = content_range {
        headers.insert(
            CONTENT_RANGE,
            HeaderValue::from_str(&range).expect("content range is a valid header value"),
        );
    }
    headers.insert(CONTENT_LENGTH, HeaderValue::from(content_length));
    response
}

pub(crate) fn content_type_for(rel: &str) -> &'static str {
    let extension = rel
        .rsplit_once('.')
        .map(|(_, extension)| extension.to_ascii_lowercase());
    match extension.as_deref() {
        Some("html" | "htm") => "text/html; charset=utf-8",
        Some("css") => "text/css; charset=utf-8",
        Some("js" | "mjs") => "text/javascript; charset=utf-8",
        Some("json" | "map") => "application/json; charset=utf-8",
        Some("webmanifest") => "application/manifest+json; charset=utf-8",
        Some("svg") => "image/svg+xml",
        Some("png") => "image/png",
        Some("jpg" | "jpeg") => "image/jpeg",
        Some("gif") => "image/gif",
        Some("webp") => "image/webp",
        Some("avif") => "image/avif",
        Some("ico") => "image/x-icon",
        Some("woff2") => "font/woff2",
        Some("woff") => "font/woff",
        Some("ttf") => "font/ttf",
        Some("otf") => "font/otf",
        Some("wasm") => "application/wasm",
        Some("txt") => "text/plain; charset=utf-8",
        Some("xml") => "application/xml",
        Some("pdf") => "application/pdf",
        Some("mp4") => "video/mp4",
        Some("webm") => "video/webm",
        Some("mp3") => "audio/mpeg",
        Some("wav") => "audio/wav",
        Some("ogg") => "audio/ogg",
        _ => "application/octet-stream",
    }
}

/// 按 RFC 9110 弱比较规则匹配 `If-None-Match`（支持 `*`、逗号分隔列表及 `W/` 弱标签）。
fn matches_if_none_match(headers: &HeaderMap, etag: &str) -> bool {
    let ours = etag.strip_prefix("W/").unwrap_or(etag);
    headers.get_all(IF_NONE_MATCH).iter().any(|value| {
        value.to_str().ok().is_some_and(|raw| {
            raw.split(',').map(str::trim).any(|candidate| {
                candidate == "*" || candidate.strip_prefix("W/").unwrap_or(candidate) == ours
            })
        })
    })
}
