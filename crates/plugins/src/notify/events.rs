//! Notify 插件脱敏事件定义与接入点：携带通知模板名、通道、收件人类型、结果分类、尝试次数与请求 ID，不携带收件人明文标识或正文。

use serde::{Deserialize, Serialize};
use std::sync::Arc;

/// 通知生命周期脱敏事件结果分类。
#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
#[non_exhaustive]
pub enum NotifyEventOutcome {
    Enqueued,
    Delivered,
    Retried,
    DeadLettered,
}

/// 通知标准脱敏审计/可观测事件载荷。
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[non_exhaustive]
pub struct NotifyEvent {
    #[serde(default)]
    pub outcome: Option<NotifyEventOutcome>,
    #[serde(default)]
    pub channel: String,
    #[serde(default)]
    pub notification_name: String,
    #[serde(default)]
    pub recipient_kind: String,
    #[serde(default)]
    pub attempts: u32,
    #[serde(default)]
    pub request_id: Option<String>,
}

impl NotifyEvent {
    /// 构造标准脱敏通知事件（不接收收件人明文 ID 与通知正文）。
    pub fn new(
        outcome: NotifyEventOutcome,
        channel: impl Into<String>,
        notification_name: impl Into<String>,
        recipient_kind: impl Into<String>,
    ) -> Self {
        Self {
            outcome: Some(outcome),
            channel: channel.into(),
            notification_name: notification_name.into(),
            recipient_kind: recipient_kind.into(),
            attempts: 0,
            request_id: kxed_core::audit::current_request_id(),
        }
    }

    #[must_use]
    pub fn with_attempts(mut self, attempts: u32) -> Self {
        self.attempts = attempts;
        self
    }
}

/// Notify 脱敏事件发射的预留接入点，可由事件总线或审计管线注入。
pub trait NotifyEventSink: Send + Sync {
    fn emit(&self, event: NotifyEvent);
}

/// 包装在 `AppState` 中的可选通知事件接收器。
#[derive(Clone)]
pub struct NotifyEventHook(Arc<dyn NotifyEventSink>);

impl NotifyEventHook {
    pub fn new(sink: Arc<dyn NotifyEventSink>) -> Self {
        Self(sink)
    }

    pub fn emit(&self, event: NotifyEvent) {
        self.0.emit(event);
    }
}
