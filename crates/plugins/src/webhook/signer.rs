//! 出站 Webhook HMAC-SHA256 签名器与请求头脱敏工具。

use super::types::WebhookOutboxRecord;
use axum::http::{HeaderMap, HeaderName, HeaderValue};
use kxed_core::crypto::{SignatureError, Webhook, WebhookScheme, WebhookSecretError};
use kxed_core::TraceContext;
use kxed_utils::redact::{is_sensitive_header, mask_header_value, DEFAULT_REDACTED_PLACEHOLDER};
use std::collections::BTreeMap;
use std::fmt;

/// 脱敏后的敏感请求头占位符。
pub const REDACTED_HEADER_VALUE: &str = DEFAULT_REDACTED_PLACEHOLDER;

/// 出站 Webhook HMAC-SHA256 签名器，复用 `kxed_core::crypto::Webhook` 全部签名方案且 `Debug` 自动脱敏。
#[derive(Clone)]
pub struct WebhookSigner {
    webhook: Webhook,
}

impl fmt::Debug for WebhookSigner {
    fn fmt(&self, formatter: &mut fmt::Formatter<'_>) -> fmt::Result {
        formatter
            .debug_struct("WebhookSigner")
            .field("scheme", &self.webhook.scheme())
            .field("secret", &"[redacted]")
            .finish()
    }
}

impl WebhookSigner {
    /// 使用默认 `kxed` 方案（`Kxed-Signature: sha256=<hex>` 与 `Kxed-Timestamp`）构造签名器。
    pub fn new(secret: &str) -> Result<Self, WebhookSecretError> {
        Self::with_scheme(WebhookScheme::Kxed, secret)
    }

    /// 按指定 [`WebhookScheme`] 与密钥原文构造签名器。
    pub fn with_scheme(scheme: WebhookScheme, secret: &str) -> Result<Self, WebhookSecretError> {
        Ok(Self {
            webhook: Webhook::new(scheme, secret)?,
        })
    }

    /// 从已配置的 [`Webhook`] 句柄构造签名器（支持 `app.key` 派生与多密钥轮换）。
    pub fn from_webhook(webhook: Webhook) -> Self {
        Self { webhook }
    }

    /// 返回当前使用的签名方案。
    pub fn scheme(&self) -> WebhookScheme {
        self.webhook.scheme()
    }

    /// 使用当前时间戳为请求体生成签名头。
    pub fn sign(&self, body: &[u8]) -> HeaderMap {
        self.webhook.sign(body)
    }

    /// 按给定时间戳与消息 ID 生成确定性签名头，适用于测试或外部时钟控制。
    pub fn sign_at(&self, body: &[u8], timestamp: u64, id: &str) -> HeaderMap {
        self.webhook.sign_at(body, timestamp, id)
    }

    /// 校验入站或自环请求头与原始请求体。
    pub fn verify(&self, headers: &HeaderMap, body: &[u8]) -> Result<(), SignatureError> {
        self.webhook.verify(headers, body)
    }

    /// 按指定当前时刻校验签名与时间窗。
    pub fn verify_at(
        &self,
        headers: &HeaderMap,
        body: &[u8],
        now: u64,
    ) -> Result<Option<u64>, SignatureError> {
        self.webhook.verify_at(headers, body, now)
    }
}

/// 脱敏 HTTP 请求头：对 `Authorization`、`Cookie`、`X-Api-Key` 及含 `secret`/`token`/`password`/`auth` 的头替换为 `[REDACTED]`。
pub fn mask_headers(headers: &HeaderMap) -> BTreeMap<String, String> {
    let mut masked = BTreeMap::new();
    for name in headers.keys() {
        let lower = name.as_str().to_ascii_lowercase();
        let value = if is_sensitive_header(&lower) {
            REDACTED_HEADER_VALUE.to_owned()
        } else {
            let values: Vec<String> = headers
                .get_all(name)
                .iter()
                .map(|raw| match raw.to_str() {
                    Ok(text) => mask_header_value(&lower, text).into_owned(),
                    Err(_) => "[BINARY]".to_owned(),
                })
                .collect();
            values.join(", ")
        };
        masked.insert(lower, value);
    }
    masked
}

/// 脱敏键值表形式的请求头，确保持久化或日志留痕绝不落明文凭据。
pub fn mask_header_map(headers: &BTreeMap<String, String>) -> BTreeMap<String, String> {
    kxed_utils::redact::mask_header_map(headers)
}

/// 判定请求头名是否承载认证凭据或密钥。
pub fn is_sensitive_header_name(name: &str) -> bool {
    is_sensitive_header(name)
}

pub(super) fn build_wire_headers(
    record: &WebhookOutboxRecord,
    signer: &WebhookSigner,
    now_ms: i64,
) -> HeaderMap {
    let ts = (now_ms.max(0) / 1_000) as u64;
    let mut headers = signer.sign_at(&record.payload, ts, &record.id);
    if let Ok(value) = HeaderValue::try_from(record.id.as_str()) {
        headers.insert(HeaderName::from_static("idempotency-key"), value);
    }
    if !record.event_type.is_empty() {
        if let Ok(value) = HeaderValue::try_from(record.event_type.as_str()) {
            headers.insert(HeaderName::from_static("x-kxed-event"), value);
        }
    }
    headers
        .entry(HeaderName::from_static("content-type"))
        .or_insert(HeaderValue::from_static("application/json"));
    for (name, value) in &record.headers_masked {
        if is_sensitive_header_name(name) {
            continue;
        }
        if let (Ok(header_name), Ok(header_value)) = (
            HeaderName::from_bytes(name.as_bytes()),
            HeaderValue::try_from(value.as_str()),
        ) {
            headers.entry(header_name).or_insert(header_value);
        }
    }
    if let Some(request_id) = &record.request_id {
        if let Ok(value) = HeaderValue::try_from(request_id.as_str()) {
            headers
                .entry(HeaderName::from_static("x-request-id"))
                .or_insert(value);
        }
    }
    if let Some(traceparent) = kxed_core::trace::current()
        .map(TraceContext::to_traceparent)
        .or_else(|| record.traceparent.clone())
    {
        if let Ok(value) = HeaderValue::try_from(traceparent.as_str()) {
            headers
                .entry(HeaderName::from_static("traceparent"))
                .or_insert(value);
        }
    }
    headers
}
