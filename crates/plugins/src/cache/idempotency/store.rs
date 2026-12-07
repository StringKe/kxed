use axum::body::Body;
use axum::http::header::{HeaderName, HeaderValue, CONTENT_LENGTH, SET_COOKIE};
use axum::http::response::Parts;
use axum::http::{Method, StatusCode};
use axum::response::Response;
use bytes::Bytes;
use serde::{Deserialize, Serialize};
use std::sync::atomic::{AtomicU64, Ordering};
use std::time::UNIX_EPOCH;

/// 响应头名称：携带本次幂等执行对应的 64 位时间有序操作编号。
pub const IDEMPOTENCY_OPERATION_ID_HEADER: &str = "idempotency-operation-id";

pub(crate) const IDEMPOTENCY_REPLAYED: HeaderName = HeaderName::from_static("idempotency-replayed");
pub(crate) const IDEMPOTENCY_OPERATION_ID: HeaderName =
    HeaderName::from_static(IDEMPOTENCY_OPERATION_ID_HEADER);
const IN_FLIGHT_PREFIX_V1: &str = "in_flight:v1:";
const COMPLETED_PREFIX_V1: &[u8] = b"done:v1:";
const IN_FLIGHT_PREFIX: &str = "in_flight:v2:";
const COMPLETED_PREFIX: &[u8] = b"done:v2:";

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
    IDEMPOTENCY_OPERATION_ID_HEADER,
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

/// 将自定义业务指纹哈希为定长摘要，避免超长或含分隔符的业务键撑大缓存值。
pub(crate) fn hash_custom_fingerprint(raw: &str) -> String {
    blake3::hash(raw.as_bytes()).to_hex().to_string()
}

#[derive(Clone, Debug, Serialize, Deserialize)]
struct InFlightRecord {
    owner: String,
    operation_id: String,
    fingerprint: String,
    started_at_ms: u128,
}

/// 生成单次请求独占的 UTF-8 占坑标记，供 `insert_if_absent` / `compare_and_swap` / `remove_if_equal` 共用。
pub(crate) fn encode_in_flight(fingerprint: &str, operation_id: &str) -> String {
    let seq = OWNER_SEQ.fetch_add(1, Ordering::Relaxed);
    let now = now_ms();
    let mut hasher = blake3::Hasher::new();
    hasher.update(&std::process::id().to_le_bytes());
    hasher.update(&seq.to_le_bytes());
    hasher.update(&now.to_le_bytes());
    let hex = hasher.finalize().to_hex();
    let record = InFlightRecord {
        owner: hex.as_str()[..32].to_owned(),
        operation_id: operation_id.to_owned(),
        fingerprint: fingerprint.to_owned(),
        started_at_ms: now,
    };
    let json =
        serde_json::to_string(&record).expect("in-flight record serialization is infallible");
    format!("{IN_FLIGHT_PREFIX}{json}")
}

#[derive(Clone, Debug, Serialize, Deserialize)]
pub(crate) struct CompletedRecord {
    pub(crate) fingerprint: String,
    #[serde(default)]
    pub(crate) operation_id: Option<String>,
    pub(crate) status: u16,
    pub(crate) headers: Vec<(String, Vec<u8>)>,
    pub(crate) body: Vec<u8>,
}

impl CompletedRecord {
    pub(crate) fn from_response(
        fingerprint: String,
        operation_id: String,
        parts: &Parts,
        body: Bytes,
    ) -> Self {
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
            operation_id: Some(operation_id),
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
        if let Some(op_id) = self.operation_id.as_deref().filter(|id| !id.is_empty()) {
            if let Ok(header) = HeaderValue::from_str(op_id) {
                builder = builder.header(IDEMPOTENCY_OPERATION_ID, header);
            }
        }
        builder
            .body(Body::from(self.body.clone()))
            .expect("replayed response headers are valid")
    }
}

pub(crate) enum StoredEntry {
    InFlight {
        fingerprint: String,
        operation_id: Option<String>,
    },
    Completed(CompletedRecord),
    Corrupt,
}

pub(crate) fn decode_entry(raw: &[u8]) -> StoredEntry {
    if let Some(rest) = raw
        .strip_prefix(COMPLETED_PREFIX)
        .or_else(|| raw.strip_prefix(COMPLETED_PREFIX_V1))
    {
        return serde_json::from_slice::<CompletedRecord>(rest)
            .map(StoredEntry::Completed)
            .unwrap_or(StoredEntry::Corrupt);
    }
    if let Ok(text) = std::str::from_utf8(raw) {
        if let Some(rest) = text.strip_prefix(IN_FLIGHT_PREFIX) {
            return serde_json::from_str::<InFlightRecord>(rest)
                .map(|record| StoredEntry::InFlight {
                    fingerprint: record.fingerprint,
                    operation_id: Some(record.operation_id),
                })
                .unwrap_or(StoredEntry::Corrupt);
        }
        if let Some(rest) = text.strip_prefix(IN_FLIGHT_PREFIX_V1) {
            let mut parts = rest.splitn(3, ':');
            let _owner = parts.next();
            if let Some(fingerprint) = parts.next() {
                if !fingerprint.is_empty() && parts.next().is_some() {
                    return StoredEntry::InFlight {
                        fingerprint: fingerprint.to_owned(),
                        operation_id: None,
                    };
                }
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

pub(crate) fn attach_operation_id_header(response: &mut Response, operation_id: &str) {
    if let Ok(value) = HeaderValue::from_str(operation_id) {
        response
            .headers_mut()
            .insert(IDEMPOTENCY_OPERATION_ID, value);
    }
}

fn now_ms() -> u128 {
    kxed_core::clock::now()
        .duration_since(UNIX_EPOCH)
        .map_or(0, |elapsed| elapsed.as_millis())
}

/// 保证 handler panic 或请求取消丢弃 future 时仅释放自己写入的占坑标记。
pub(crate) struct InFlightGuard {
    cache: crate::cache::Cache,
    key: String,
    marker: Option<String>,
}

impl InFlightGuard {
    pub(crate) fn new(cache: crate::cache::Cache, key: String, marker: String) -> Self {
        Self {
            cache,
            key,
            marker: Some(marker),
        }
    }

    pub(crate) fn disarm(&mut self) {
        self.marker = None;
    }

    pub(crate) async fn release_now(&mut self) {
        if let Some(marker) = self.marker.take() {
            let _ = self.cache.remove_if_equal(&self.key, &marker).await;
        }
    }
}

impl Drop for InFlightGuard {
    fn drop(&mut self) {
        if let Some(marker) = self.marker.take() {
            let (cache, key) = (self.cache.clone(), std::mem::take(&mut self.key));
            if let Ok(handle) = tokio::runtime::Handle::try_current() {
                handle.spawn(async move {
                    let _ = cache.remove_if_equal(&key, &marker).await;
                });
            }
        }
    }
}
