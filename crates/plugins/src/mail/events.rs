//! 邮件发信标准脱敏事件与进程内/跨节点事件总线；严禁携带收件人邮箱明文、主题或正文。

use serde::{Deserialize, Serialize};
use std::sync::Arc;
use tokio::sync::broadcast;

#[cfg(any(feature = "domain-events", feature = "i18n-db"))]
use std::sync::{PoisonError, RwLock};

/// 进程内邮件事件广播通道的默认有界容量。
pub const DEFAULT_EVENT_CHANNEL_CAPACITY: usize = 256;

/// 邮件发送成功事件（严格脱敏：仅含通道、可选模板名、收件人数、附件字节数与耗时，不含邮箱明文、主题或正文）。
#[cfg_attr(
    any(feature = "domain-events", feature = "i18n-db"),
    kxed_runtime::event::event(name = "kxed.mail.sent")
)]
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct MailSentEvent {
    pub channel: String,
    pub template: Option<String>,
    pub recipient_count: usize,
    pub attachment_bytes: usize,
    pub duration_ms: i64,
    pub occurred_at_ms: i64,
}

/// 邮件发送失败事件（严格脱敏：仅含通道、可选模板名、收件人数、失败类别与耗时，不含邮箱明文、主题或正文）。
#[cfg_attr(
    any(feature = "domain-events", feature = "i18n-db"),
    kxed_runtime::event::event(name = "kxed.mail.send_failed")
)]
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct MailSendFailedEvent {
    pub channel: String,
    pub template: Option<String>,
    pub recipient_count: usize,
    pub outcome: String,
    pub duration_ms: i64,
    pub occurred_at_ms: i64,
}

/// 进程内邮件事件流承载的统一脱敏事件。
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(tag = "kind", rename_all = "snake_case")]
pub enum MailEvent {
    Sent(MailSentEvent),
    SendFailed(MailSendFailedEvent),
}

struct MailEventBusInner {
    sender: broadcast::Sender<MailEvent>,
    #[cfg(any(feature = "domain-events", feature = "i18n-db"))]
    runtime_events: RwLock<Option<Arc<kxed_runtime::event::EventService>>>,
}

/// 邮件脱敏事件广播总线；未接入 `EventPlugin` 时仍正常向进程内订阅方推送。
#[derive(Clone)]
pub struct MailEventBus {
    inner: Arc<MailEventBusInner>,
}

impl Default for MailEventBus {
    fn default() -> Self {
        Self::new()
    }
}

impl std::fmt::Debug for MailEventBus {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("MailEventBus")
            .field("receiver_count", &self.inner.sender.receiver_count())
            .finish_non_exhaustive()
    }
}

impl MailEventBus {
    pub fn new() -> Self {
        Self::with_capacity(DEFAULT_EVENT_CHANNEL_CAPACITY)
    }

    pub fn with_capacity(capacity: usize) -> Self {
        let (sender, _) = broadcast::channel(capacity.max(1));
        Self {
            inner: Arc::new(MailEventBusInner {
                sender,
                #[cfg(any(feature = "domain-events", feature = "i18n-db"))]
                runtime_events: RwLock::new(None),
            }),
        }
    }

    /// 订阅进程内邮件发送成功/失败脱敏事件流。
    pub fn subscribe(&self) -> broadcast::Receiver<MailEvent> {
        self.inner.sender.subscribe()
    }

    /// 当前活跃的进程内订阅者数量。
    pub fn subscriber_count(&self) -> usize {
        self.inner.sender.receiver_count()
    }

    #[cfg(any(feature = "domain-events", feature = "i18n-db"))]
    pub(crate) fn bind_event_service(&self, service: Arc<kxed_runtime::event::EventService>) {
        *self
            .inner
            .runtime_events
            .write()
            .unwrap_or_else(PoisonError::into_inner) = Some(service);
    }

    #[allow(clippy::too_many_arguments)]
    pub(crate) fn record_send_result(
        &self,
        channel: &'static str,
        template: Option<String>,
        recipient_count: usize,
        attachment_bytes: usize,
        outcome: &'static str,
        started: std::time::Instant,
        failed: bool,
    ) {
        let elapsed = started.elapsed();
        let duration_ms = kxed_utils::time::duration_ms_i64(elapsed);
        let occurred_at_ms = kxed_utils::time::now_unix_ms_i64();
        crate::mail::trace::record_send(
            channel,
            template.as_deref(),
            recipient_count,
            attachment_bytes,
            outcome,
            started,
            failed,
        );
        if failed {
            self.publish_failed(MailSendFailedEvent {
                channel: channel.to_owned(),
                template,
                recipient_count,
                outcome: outcome.to_owned(),
                duration_ms,
                occurred_at_ms,
            });
        } else {
            self.publish_sent(MailSentEvent {
                channel: channel.to_owned(),
                template,
                recipient_count,
                attachment_bytes,
                duration_ms,
                occurred_at_ms,
            });
        }
    }

    pub(crate) fn publish_sent(&self, event: MailSentEvent) {
        let _ = self.inner.sender.send(MailEvent::Sent(event.clone()));
        self.emit_runtime_sent(event);
    }

    pub(crate) fn publish_failed(&self, event: MailSendFailedEvent) {
        let _ = self.inner.sender.send(MailEvent::SendFailed(event.clone()));
        self.emit_runtime_failed(event);
    }

    #[cfg(any(feature = "domain-events", feature = "i18n-db"))]
    fn emit_runtime_sent(&self, event: MailSentEvent) {
        let service = self
            .inner
            .runtime_events
            .read()
            .unwrap_or_else(PoisonError::into_inner)
            .clone();
        let Some(service) = service else {
            return;
        };
        if let Err(reason) = service.emit(event) {
            tracing::warn!(
                target: "kxed::mail",
                reason = ?reason,
                "mail sent event was not delivered to EventService"
            );
        }
    }

    #[cfg(not(any(feature = "domain-events", feature = "i18n-db")))]
    fn emit_runtime_sent(&self, _event: MailSentEvent) {}

    #[cfg(any(feature = "domain-events", feature = "i18n-db"))]
    fn emit_runtime_failed(&self, event: MailSendFailedEvent) {
        let service = self
            .inner
            .runtime_events
            .read()
            .unwrap_or_else(PoisonError::into_inner)
            .clone();
        let Some(service) = service else {
            return;
        };
        if let Err(reason) = service.emit(event) {
            tracing::warn!(
                target: "kxed::mail",
                reason = ?reason,
                "mail send_failed event was not delivered to EventService"
            );
        }
    }

    #[cfg(not(any(feature = "domain-events", feature = "i18n-db")))]
    fn emit_runtime_failed(&self, _event: MailSendFailedEvent) {}
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::mail::{MailError, MailFake, MailMessage, Mailer};

    #[tokio::test]
    async fn mailer_emits_redacted_sent_and_failed_events() {
        let fake = MailFake::new();
        let mailer = Mailer::fake(&fake);
        let mut rx = mailer.subscribe();

        let secret_addr = "vip-secret-user@example.com";
        let secret_subject = "TopSecretResetCode-998877";
        let secret_body = "Confidential body payload";

        mailer
            .send(
                MailMessage::new()
                    .from("noreply@example.com")
                    .to(secret_addr)
                    .cc("second@example.com")
                    .subject(secret_subject)
                    .text(secret_body),
            )
            .await
            .unwrap();

        let sent = rx.recv().await.expect("sent event");
        let sent_json = serde_json::to_string(&sent).unwrap();
        assert!(!sent_json.contains(secret_addr), "{sent_json}");
        assert!(!sent_json.contains(secret_subject), "{sent_json}");
        assert!(!sent_json.contains(secret_body), "{sent_json}");
        match sent {
            MailEvent::Sent(evt) => {
                assert_eq!(evt.channel, "fake");
                assert_eq!(evt.recipient_count, 2);
                assert_eq!(evt.attachment_bytes, 0);
                assert!(evt.occurred_at_ms > 0);
            }
            other => panic!("unexpected event: {other:?}"),
        }

        fake.fail_next(MailError::Timeout {
            reason: "smtp down".to_owned(),
        });
        let err = mailer
            .send(
                MailMessage::new()
                    .from("noreply@example.com")
                    .to(secret_addr)
                    .subject(secret_subject)
                    .text(secret_body),
            )
            .await
            .unwrap_err();
        assert!(matches!(err, MailError::Timeout { .. }));

        let failed = rx.recv().await.expect("failed event");
        let failed_json = serde_json::to_string(&failed).unwrap();
        assert!(!failed_json.contains(secret_addr), "{failed_json}");
        assert!(!failed_json.contains(secret_subject), "{failed_json}");
        assert!(!failed_json.contains(secret_body), "{failed_json}");
        match failed {
            MailEvent::SendFailed(evt) => {
                assert_eq!(evt.channel, "fake");
                assert_eq!(evt.recipient_count, 1);
                assert_eq!(evt.outcome, "timeout");
            }
            other => panic!("unexpected event: {other:?}"),
        }
    }
}
