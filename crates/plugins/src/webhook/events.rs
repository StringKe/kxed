//! Webhook 插件标准脱敏事件定义与接入点：只暴露事件类型、投递 ID、状态码与结果分类，严禁携带明文密钥、签名头或请求体。

use serde::{Deserialize, Serialize};
use std::sync::Arc;

/// Webhook 生命周期标准脱敏事件类别。
#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
#[non_exhaustive]
pub enum WebhookEventKind {
    Enqueued,
    Delivered,
    Retried,
    DeadLettered,
    Uncertain,
    InboundRejected,
}

/// Webhook 标准脱敏审计/可观测事件载荷。
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[non_exhaustive]
pub struct WebhookEvent {
    #[serde(default)]
    pub kind: Option<WebhookEventKind>,
    #[serde(default)]
    pub delivery_id: String,
    #[serde(default)]
    pub event_type: String,
    #[serde(default)]
    pub attempt: u32,
    #[serde(default)]
    pub status_code: Option<u16>,
    #[serde(default)]
    pub request_id: Option<String>,
}

impl WebhookEvent {
    /// 构造标准脱敏 Webhook 事件。
    pub fn new(
        kind: WebhookEventKind,
        delivery_id: impl Into<String>,
        event_type: impl Into<String>,
    ) -> Self {
        Self {
            kind: Some(kind),
            delivery_id: delivery_id.into(),
            event_type: event_type.into(),
            attempt: 0,
            status_code: None,
            request_id: kxed_core::audit::current_request_id(),
        }
    }

    #[must_use]
    pub fn with_attempt(mut self, attempt: u32) -> Self {
        self.attempt = attempt;
        self
    }

    #[must_use]
    pub fn with_status_code(mut self, status_code: Option<u16>) -> Self {
        self.status_code = status_code;
        self
    }
}

/// Webhook 标准脱敏事件发射预留/接入点（可由统一事件总线或外部审计管线实现）。
pub trait WebhookEventSink: Send + Sync {
    fn emit(&self, event: WebhookEvent);
}

/// 包装在 `AppState` 中的可选 Webhook 事件接收器。
#[derive(Clone)]
pub struct WebhookEventHook(Arc<dyn WebhookEventSink>);

impl WebhookEventHook {
    pub fn new(sink: Arc<dyn WebhookEventSink>) -> Self {
        Self(sink)
    }

    pub fn emit(&self, event: WebhookEvent) {
        self.0.emit(event);
    }
}
