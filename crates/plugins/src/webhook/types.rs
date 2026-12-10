//! 持久化 Signed Webhook Outbox 的核心数据结构、退避策略与存储/传输 trait。

use crate::outbox::{BackoffSchedule, OutboxRelayPolicy};
use axum::http::HeaderMap;
use futures_util::future::BoxFuture;
use kxed_utils::text::{mask_url_credentials, truncate_chars_with_ellipsis};
use serde::{Deserialize, Serialize};
use std::collections::BTreeMap;
use std::time::Duration;

const MAX_ERROR_CHARS: usize = 512;

/// Signed Webhook Outbox 错误。
#[derive(Clone, Debug, PartialEq, Eq, thiserror::Error)]
#[non_exhaustive]
pub enum WebhookOutboxError {
    /// 入队参数非法（如空 URL 或请求体序列化失败）。
    #[error("invalid webhook outbox request: {0}")]
    InvalidRequest(String),
    /// 持久化存储读写失败。
    #[error("webhook outbox store error: {0}")]
    Store(String),
    /// 传输层发送失败。
    #[error("webhook transport error: {0}")]
    Transport(String),
}

/// Outbox 投递状态。
#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum WebhookDeliveryStatus {
    Pending,
    Delivered,
    DeadLetter,
}

impl WebhookDeliveryStatus {
    pub fn as_str(self) -> &'static str {
        match self {
            Self::Pending => "pending",
            Self::Delivered => "delivered",
            Self::DeadLetter => "dead_letter",
        }
    }

    pub fn parse(raw: &str) -> Option<Self> {
        match raw {
            "pending" => Some(Self::Pending),
            "delivered" => Some(Self::Delivered),
            "dead_letter" => Some(Self::DeadLetter),
            _ => None,
        }
    }
}

/// 指数退避与轮询参数。
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct WebhookBackoffPolicy {
    pub max_attempts: u32,
    pub base_delay: Duration,
    pub max_delay: Duration,
    pub poll_interval: Duration,
    pub batch_size: usize,
}

impl Default for WebhookBackoffPolicy {
    fn default() -> Self {
        Self {
            max_attempts: 5,
            base_delay: Duration::from_secs(1),
            max_delay: Duration::from_secs(60),
            poll_interval: Duration::from_secs(5),
            batch_size: 32,
        }
    }
}

impl WebhookBackoffPolicy {
    /// 转换为统一的 Outbox Relay 运行策略（默认租约沿用 `max_delay`）。
    pub fn relay_policy(&self) -> OutboxRelayPolicy {
        OutboxRelayPolicy::new(
            self.poll_interval,
            u32::try_from(self.batch_size).unwrap_or(u32::MAX),
            self.max_attempts,
            self.max_delay,
            BackoffSchedule::new(self.base_delay, self.max_delay),
        )
    }

    /// 计算第 `attempt` 次失败后的指数退避时长：`base_delay * 2^(attempt - 1)`，封顶 `max_delay`。
    pub fn delay_for_attempt(&self, attempt: u32) -> Duration {
        self.relay_policy().backoff(attempt)
    }
}

/// 写入 Outbox 的投递请求（不含签名密钥，签名在投递时由 `WebhookSigner` 实时计算）。
#[derive(Clone, Debug)]
pub struct WebhookEnqueueRequest {
    pub id: Option<String>,
    pub url: String,
    pub event_type: String,
    pub payload: Vec<u8>,
    pub headers: BTreeMap<String, String>,
    pub request_id: Option<String>,
    pub traceparent: Option<String>,
}

impl WebhookEnqueueRequest {
    /// 使用原始字节构造入队请求。
    pub fn new(
        url: impl Into<String>,
        event_type: impl Into<String>,
        payload: impl Into<Vec<u8>>,
    ) -> Self {
        Self {
            id: None,
            url: url.into(),
            event_type: event_type.into(),
            payload: payload.into(),
            headers: BTreeMap::new(),
            request_id: None,
            traceparent: None,
        }
    }

    /// 将可序列化对象编码为 JSON 构造入队请求。
    pub fn json<T: Serialize + ?Sized>(
        url: impl Into<String>,
        event_type: impl Into<String>,
        body: &T,
    ) -> Result<Self, WebhookOutboxError> {
        let payload = serde_json::to_vec(body)
            .map_err(|error| WebhookOutboxError::InvalidRequest(error.to_string()))?;
        Ok(Self::new(url, event_type, payload))
    }

    /// 指定外部幂等键 ID；未指定时自动生成唯一 ID。
    #[must_use]
    pub fn with_id(mut self, id: impl Into<String>) -> Self {
        self.id = Some(id.into());
        self
    }

    /// 附加非敏感自定义请求头；敏感头在落库与留痕时会被自动脱敏，不落明文。
    #[must_use]
    pub fn with_header(mut self, name: impl Into<String>, value: impl Into<String>) -> Self {
        self.headers.insert(name.into(), value.into());
        self
    }

    /// 显式指定关联的 `request_id`；未指定时在入队时自动从当前请求作用域捕获。
    #[must_use]
    pub fn with_request_id(mut self, request_id: impl Into<String>) -> Self {
        self.request_id = Some(request_id.into());
        self
    }

    /// 显式指定 W3C `traceparent`；未指定时在入队时自动从当前 trace 上下文捕获。
    #[must_use]
    pub fn with_traceparent(mut self, traceparent: impl Into<String>) -> Self {
        self.traceparent = Some(traceparent.into());
        self
    }
}

/// 单次外呼尝试的脱敏留痕记录。
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct WebhookAttemptRecord {
    pub attempt: u32,
    pub attempted_at_ms: i64,
    pub status_code: Option<u16>,
    pub error: Option<String>,
    pub request_headers_masked: BTreeMap<String, String>,
    pub next_retry_at_ms: Option<i64>,
}

/// 持久化在 Outbox 中的投递记录与历史尝试留痕。
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct WebhookOutboxRecord {
    pub id: String,
    pub url: String,
    pub event_type: String,
    pub payload: Vec<u8>,
    pub headers_masked: BTreeMap<String, String>,
    pub status: WebhookDeliveryStatus,
    pub attempts: u32,
    pub next_attempt_at_ms: i64,
    pub last_status_code: Option<u16>,
    pub last_error: Option<String>,
    pub attempt_history: Vec<WebhookAttemptRecord>,
    pub created_at_ms: i64,
    pub updated_at_ms: i64,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub request_id: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub traceparent: Option<String>,
}

/// 单轮 Outbox 投递统计。
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct OutboxTickReport {
    pub claimed: usize,
    pub delivered: usize,
    pub retried: usize,
    pub dead_lettered: usize,
}

/// 传输层实际外呼的签名请求。
#[derive(Clone, Debug)]
pub struct WebhookDeliveryRequest {
    pub id: String,
    pub url: String,
    pub event_type: String,
    pub headers: HeaderMap,
    pub body: Vec<u8>,
}

/// 传输层成功响应摘要。
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct WebhookDeliveryResponse {
    pub status: u16,
}

/// 传输层失败结果，标记是否应进入指数退避重试。
#[derive(Clone, Debug, PartialEq, Eq)]
#[non_exhaustive]
pub struct WebhookTransportError {
    pub status: Option<u16>,
    pub retryable: bool,
    pub message: String,
}

impl WebhookTransportError {
    pub fn retryable(status: Option<u16>, message: impl Into<String>) -> Self {
        Self {
            status,
            retryable: true,
            message: sanitize_error_text(&message.into()),
        }
    }

    pub fn permanent(status: Option<u16>, message: impl Into<String>) -> Self {
        Self {
            status,
            retryable: false,
            message: sanitize_error_text(&message.into()),
        }
    }
}

/// 出站 Webhook HTTP 传输抽象，便于接入 `HttpClient` 或单测桩实现。
pub trait WebhookTransport: Send + Sync {
    fn send(
        &self,
        request: WebhookDeliveryRequest,
    ) -> BoxFuture<'_, Result<WebhookDeliveryResponse, WebhookTransportError>>;
}

/// 持久化 Outbox 存储抽象（支持内存实现与 SeaORM SQL 实现）。
pub trait WebhookOutboxStore: Send + Sync {
    fn enqueue(&self, record: WebhookOutboxRecord)
        -> BoxFuture<'_, Result<(), WebhookOutboxError>>;

    fn claim_due(
        &self,
        now_ms: i64,
        limit: usize,
    ) -> BoxFuture<'_, Result<Vec<WebhookOutboxRecord>, WebhookOutboxError>>;

    fn mark_delivered(
        &self,
        id: &str,
        attempt: WebhookAttemptRecord,
    ) -> BoxFuture<'_, Result<(), WebhookOutboxError>>;

    fn schedule_retry(
        &self,
        id: &str,
        next_attempt_at_ms: i64,
        attempt: WebhookAttemptRecord,
    ) -> BoxFuture<'_, Result<(), WebhookOutboxError>>;

    fn mark_dead_letter(
        &self,
        id: &str,
        attempt: WebhookAttemptRecord,
    ) -> BoxFuture<'_, Result<(), WebhookOutboxError>>;

    fn get(
        &self,
        id: &str,
    ) -> BoxFuture<'_, Result<Option<WebhookOutboxRecord>, WebhookOutboxError>>;
}

impl<T: WebhookOutboxStore + ?Sized> WebhookOutboxStore for std::sync::Arc<T> {
    fn enqueue(
        &self,
        record: WebhookOutboxRecord,
    ) -> BoxFuture<'_, Result<(), WebhookOutboxError>> {
        (**self).enqueue(record)
    }

    fn claim_due(
        &self,
        now_ms: i64,
        limit: usize,
    ) -> BoxFuture<'_, Result<Vec<WebhookOutboxRecord>, WebhookOutboxError>> {
        (**self).claim_due(now_ms, limit)
    }

    fn mark_delivered(
        &self,
        id: &str,
        attempt: WebhookAttemptRecord,
    ) -> BoxFuture<'_, Result<(), WebhookOutboxError>> {
        (**self).mark_delivered(id, attempt)
    }

    fn schedule_retry(
        &self,
        id: &str,
        next_attempt_at_ms: i64,
        attempt: WebhookAttemptRecord,
    ) -> BoxFuture<'_, Result<(), WebhookOutboxError>> {
        (**self).schedule_retry(id, next_attempt_at_ms, attempt)
    }

    fn mark_dead_letter(
        &self,
        id: &str,
        attempt: WebhookAttemptRecord,
    ) -> BoxFuture<'_, Result<(), WebhookOutboxError>> {
        (**self).mark_dead_letter(id, attempt)
    }

    fn get(
        &self,
        id: &str,
    ) -> BoxFuture<'_, Result<Option<WebhookOutboxRecord>, WebhookOutboxError>> {
        (**self).get(id)
    }
}

pub(super) fn sanitize_error_text(raw: &str) -> String {
    let scrubbed = mask_url_credentials(raw);
    truncate_chars_with_ellipsis(&scrubbed, MAX_ERROR_CHARS)
}
