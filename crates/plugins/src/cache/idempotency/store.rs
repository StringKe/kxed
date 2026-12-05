use axum::body::Body;
use axum::http::header::{HeaderName, HeaderValue, CONTENT_LENGTH, SET_COOKIE};
use axum::http::response::Parts;
use axum::http::{Method, StatusCode};
use axum::response::Response;
use bytes::Bytes;
use serde::{Deserialize, Serialize};
use std::sync::atomic::{AtomicU64, Ordering};
use std::time::UNIX_EPOCH;

pub(crate) const IDEMPOTENCY_REPLAYED: HeaderName =
    HeaderName::from_static("idempotency-replayed");
const IN_FLIGHT_PREFIX: &str = "in_flight:v1:";
const COMPLETED_PREFIX: &[u8] = b"done:v1:";

const SKIPPED_HEADERS: &[&str] = &[
    "connection",
    "keep-alive",
    "proxy-authenticate",
    "proxy-authorization",
    "te",
    "trailer",
    "transfer-encoding",
    "upgrade",
    "idempotency-replayed",
];

static OWNER_SEQ: AtomicU64 = AtomicU64::new(1);

/// 构造定长安全缓存键（免疫超长客户端键触及 `MAX_KEY_BYTES`）。
pub(crate) fn storage_key(namespace: &str, scoped_key: &str) -> String {
    let mut hasher = blake3::Hasher::new();
    hasher.update(namespace.as_bytes());
    hasher.update(b"\0");
    hasher.update(scoped_key.as_bytes());
    format!("idemp:v1:{}", hasher.finalize().to_hex())
}

/// 计算请求载荷指纹（方法 + 原始路径与查询串 + 请求体字节）。
pub(crate) fn request_fingerprint(method: &Method, path_and_query: &str, body: &[u8]) -> String {
    let mut hasher = blake3::Hasher::new();
    hasher.update(method.as_str().as_bytes());
    hasher.update(b"\0");
    hasher.update(path_and_query.as_bytes());
    hasher.update(b"\0");
    hasher.update(body);
    hasher.finalize().to_hex().to_string()
}

/// 生成单次请求独占的 UTF-8 占坑标记，供 `insert_if_absent` / `compare_and_swap` / `remove_if_equal` 共用。
pub(crate) fn encode_in_flight(fingerprint: &str) -> String {
    let seq = OWNER_SEQ.fetch_add(1, Ordering::Relaxed);
    let now = now_ms();
    let mut hasher = blake3::Hasher::new();
    hasher.update(&std::process::id().to_le_bytes());
    hasher.update(&seq.to_le_bytes());
    hasher.update(&now.to_le_bytes());
    let hex = hasher.finalize().to_hex();
    let owner = &hex.as_str()[..32];
    format!("{IN_FLIGHT_PREFIX}{owner}:{fingerprint}:{now}")
}

#[derive(Clone, Debug, Serialize, Deserialize)]
pub(crate) struct CompletedRecord {
    pub(crate) fingerprint: String,
    pub(crate) status: u16,
    pub(crate) headers: Vec<(String, Vec<u8>)>,
    pub(crate) body: Vec<u8>,
}

impl CompletedRecord {
    pub(crate) fn from_response(fingerprint: String, parts: &Parts, body: Bytes) -> Self {
        let mut headers = Vec::new();
        for (name, value) in &parts.headers {
            let lower = name.as_str();
            if *name == SET_COOKIE || *name == CONTENT_LENGTH || SKIPPED_HEADERS.contains(&lower) {
                continue;
            }
            headers.push((lower.to_owned(), value.as_bytes().to_vec()));
        }
        Self {
            fingerprint,
            status: parts.status.as_u16(),
            headers,
            body: body.to_vec(),
        }
    }

    pub(crate) fn encode(&self) -> Option<Vec<u8>> {
        let json = serde_json::to_vec(self).ok()?;
        let mut out = Vec::with_capacity(COMPLETED_PREFIX.len() + json.len());
        out.extend_from_slice(COMPLETED_PREFIX);
        out.extend_from_slice(&json);
        Some(out)
    }

    pub(crate) fn to_http_response(&self, attach_header: bool) -> Response {
        let status = StatusCode::from_u16(self.status).unwrap_or(StatusCode::OK);
        let mut builder = Response::builder().status(status);
        for (name, raw_value) in &self.headers {
            let Ok(header_name) = HeaderName::from_bytes(name.as_bytes()) else {
                continue;
            };
            if let Ok(header_value) = HeaderValue::from_bytes(raw_value) {
                builder = builder.header(header_name, header_value);
            }
        }
        if let Ok(length) = HeaderValue::from_str(&self.body.len().to_string()) {
            builder = builder.header(CONTENT_LENGTH, length);
        }
        if attach_header {
            builder = builder.header(IDEMPOTENCY_REPLAYED, HeaderValue::from_static("true"));
        }
        builder
            .body(Body::from(self.body.clone()))
            .expect("replayed response headers are valid")
    }
}

pub(crate) enum StoredEntry {
    InFlight { fingerprint: String },
    Completed(CompletedRecord),
    Corrupt,
}

pub(crate) fn decode_entry(raw: &[u8]) -> StoredEntry {
    if let Some(rest) = raw.strip_prefix(COMPLETED_PREFIX) {
        return serde_json::from_slice::<CompletedRecord>(rest)
            .map(StoredEntry::Completed)
            .unwrap_or(StoredEntry::Corrupt);
    }
    if let Ok(text) = std::str::from_utf8(raw) {
        if let Some(rest) = text.strip_prefix(IN_FLIGHT_PREFIX) {
            let mut parts = rest.splitn(3, ':');
            let _owner = parts.next();
            if let Some(fingerprint) = parts.next() {
                return StoredEntry::InFlight {
                    fingerprint: fingerprint.to_owned(),
                };
            }
        }
    }
    StoredEntry::Corrupt
}

pub(crate) fn attach_replay_header(response: &mut Response, enabled: bool, replayed: bool) {
    if enabled {
        let value = if replayed { "true" } else { "false" };
        response
            .headers_mut()
            .insert(IDEMPOTENCY_REPLAYED, HeaderValue::from_static(value));
    }
}

fn now_ms() -> u128 {
    kxed_core::clock::now()
        .duration_since(UNIX_EPOCH)
        .map_or(0, |elapsed| elapsed.as_millis())
}
