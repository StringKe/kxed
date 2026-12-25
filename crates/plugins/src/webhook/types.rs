//! 持久化 Signed Webhook Outbox 的核心数据结构与退避策略。

pub use super::store_trait::{WebhookOutboxStore, WebhookTransport};

pub(super) use super::store_trait::sanitize_error_text;

use crate::outbox::{BackoffSchedule, OutboxRelayPolicy};
use kxed_core::http::HeaderMap;
use serde::{Deserialize, Serialize};
use std::collections::BTreeMap;
use std::time::Duration;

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
    pub partition_key: Option<String>,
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
            partition_key: None,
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

    /// 指定分道保序键（如 `subscription_id`）；同键记录严格按顺序投递，前驱退避时阻塞同道后续记录。
    #[must_use]
    pub fn with_partition_key(mut self, partition_key: impl Into<String>) -> Self {
        let key = partition_key.into();
        let trimmed = key.trim();
        self.partition_key = (!trimmed.is_empty()).then(|| trimmed.to_owned());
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
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub partition_key: Option<String>,
}

/// 单轮 Outbox 投递统计。
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct OutboxTickReport {
    pub claimed: usize,
    pub delivered: usize,
    pub retried: usize,
    pub dead_lettered: usize,
    pub uncertain: usize,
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

/// 传输层失败结果，标记是否应进入指数退避重试或不可重发的 `Uncertain` 终态。
#[derive(Clone, Debug, PartialEq, Eq)]
#[non_exhaustive]
pub struct WebhookTransportError {
    pub status: Option<u16>,
    pub retryable: bool,
    pub uncertain: bool,
    pub message: String,
}

impl WebhookTransportError {
    pub fn retryable(status: Option<u16>, message: impl Into<String>) -> Self {
        Self {
            status,
            retryable: true,
            uncertain: false,
            message: sanitize_error_text(&message.into()),
        }
    }

    pub fn permanent(status: Option<u16>, message: impl Into<String>) -> Self {
        Self {
            status,
            retryable: false,
            uncertain: false,
            message: sanitize_error_text(&message.into()),
        }
    }

    /// 构造不可盲目重试的 `Uncertain` 失败：强制 `retryable = false`，直接移入死信等待人工核对。
    pub fn uncertain(status: Option<u16>, message: impl Into<String>) -> Self {
        Self {
            status,
            retryable: false,
            uncertain: true,
            message: sanitize_error_text(&message.into()),
        }
    }

    pub fn is_uncertain(&self) -> bool {
        self.uncertain
    }
}
