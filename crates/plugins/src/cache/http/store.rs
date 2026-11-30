use crate::cache::http::policy::{compute_strong_etag, matches_if_none_match};
use axum::body::Body;
use axum::http::header::{
    HeaderName, HeaderValue, CONTENT_ENCODING, CONTENT_LENGTH, CONTENT_TYPE, ETAG, SET_COOKIE,
    TRANSFER_ENCODING,
};
use axum::http::response::Parts;
use axum::http::{HeaderMap, StatusCode};
use axum::response::Response;
use bytes::Bytes;
use serde::{Deserialize, Serialize};
use std::time::{Duration, SystemTime, UNIX_EPOCH};

const X_CACHE: HeaderName = HeaderName::from_static("x-cache");

/// 不可跨请求缓存的逐跳头与私密头。
const SKIPPED_HEADERS: &[&str] = &[
    "connection",
    "keep-alive",
    "proxy-authenticate",
    "proxy-authorization",
    "te",
    "trailer",
    "transfer-encoding",
    "upgrade",
    "x-cache",
];

/// 持久化到 `Cache` 后端的匿名整页响应快照。
#[derive(Clone, Debug, Serialize, Deserialize)]
pub(crate) struct CachedResponse {
    pub(crate) status: u16,
    pub(crate) headers: Vec<(String, Vec<u8>)>,
    pub(crate) etag: String,
    pub(crate) body: Vec<u8>,
    pub(crate) fresh_until_ms: Option<u64>,
}

impl CachedResponse {
    pub(crate) fn from_upstream(
        parts: &Parts,
        body: Bytes,
        ttl: Duration,
        stale_if_error: Option<Duration>,
    ) -> Self {
        let etag = parts
            .headers
            .get(ETAG)
            .and_then(|value| value.to_str().ok())
            .filter(|value| !value.trim().is_empty())
            .map(str::to_owned)
            .unwrap_or_else(|| compute_strong_etag(&body));

        let mut headers = Vec::new();
        for (name, value) in &parts.headers {
            let lower = name.as_str();
            if *name == SET_COOKIE
                || *name == ETAG
                || *name == CONTENT_LENGTH
                || SKIPPED_HEADERS.contains(&lower)
            {
                continue;
            }
            headers.push((lower.to_owned(), value.as_bytes().to_vec()));
        }

        let fresh_until_ms = stale_if_error.map(|_| {
            now_epoch_ms().saturating_add(ttl.as_millis().min(u128::from(u64::MAX)) as u64)
        });

        Self {
            status: parts.status.as_u16(),
            headers,
            etag,
            body: body.to_vec(),
            fresh_until_ms,
        }
    }

    pub(crate) fn is_fresh(&self, now_ms: u64) -> bool {
        self.fresh_until_ms.is_none_or(|until| now_ms <= until)
    }

    pub(crate) fn to_http_response(
        &self,
        is_head: bool,
        if_none_match: &[String],
        cache_status: Option<&'static str>,
    ) -> Response {
        let status = StatusCode::from_u16(self.status).unwrap_or(StatusCode::OK);
        let not_modified = status.is_success() && matches_if_none_match(if_none_match, &self.etag);
        let mut builder = Response::builder().status(if not_modified {
            StatusCode::NOT_MODIFIED
        } else {
            status
        });
        for (name, raw_value) in &self.headers {
            let Ok(header_name) = HeaderName::from_bytes(name.as_bytes()) else {
                continue;
            };
            if not_modified
                && matches!(
                    header_name,
                    CONTENT_TYPE | CONTENT_LENGTH | CONTENT_ENCODING | TRANSFER_ENCODING
                )
            {
                continue;
            }
            if let Ok(header_value) = HeaderValue::from_bytes(raw_value) {
                builder = builder.header(header_name, header_value);
            }
        }
        if let Ok(etag) = HeaderValue::from_str(&self.etag) {
            builder = builder.header(ETAG, etag);
        }
        if !not_modified {
            if let Ok(length) = HeaderValue::from_str(&self.body.len().to_string()) {
                builder = builder.header(CONTENT_LENGTH, length);
            }
        }
        if let Some(label) = cache_status {
            builder = builder.header(X_CACHE, HeaderValue::from_static(label));
        }
        let body = if not_modified || is_head {
            Body::empty()
        } else {
            Body::from(self.body.clone())
        };
        builder
            .body(body)
            .expect("cached response headers are valid")
    }
}

pub(crate) fn attach_status_header(response: &mut Response, enabled: bool, label: &'static str) {
    if enabled {
        response
            .headers_mut()
            .insert(X_CACHE, HeaderValue::from_static(label));
    }
}

pub(crate) fn declared_content_length(headers: &HeaderMap) -> Option<usize> {
    headers
        .get(CONTENT_LENGTH)
        .and_then(|value| value.to_str().ok())
        .and_then(|raw| raw.trim().parse::<usize>().ok())
}

pub(crate) fn now_epoch_ms() -> u64 {
    SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .map_or(0, |duration| {
            duration.as_millis().min(u128::from(u64::MAX)) as u64
        })
}
