use crate::mail::events::{MailEvent, MailEventBus};
use crate::mail::metrics::SendMetricGuard;
use crate::mail::smtp::build_smtp_transport;
use crate::mail::{MailAccountConfig, MailAddress, MailConfig, MailError, MailFake, MailMessage};
#[cfg(any(feature = "object-store", feature = "templates"))]
use kxed_core::plugin::AppState;
use kxed_core::plugin::{PluginError, PluginResult};
use kxed_core::AppCtx;
use lettre::{AsyncSmtpTransport, AsyncTransport, Tokio1Executor};
use std::sync::Arc;
use std::time::{Duration, Instant};
use tokio::sync::broadcast;
use tracing::Instrument;

/// 一次发信成功的回执信息。
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct MailReceipt {
    message_id: Option<String>,
    recipient_count: usize,
    attachment_bytes: usize,
}

impl MailReceipt {
    pub fn message_id(&self) -> Option<&str> {
        self.message_id.as_deref()
    }

    pub fn recipient_count(&self) -> usize {
        self.recipient_count
    }

    pub fn attachment_bytes(&self) -> usize {
        self.attachment_bytes
    }
}

enum Transport {
    Smtp(AsyncSmtpTransport<Tokio1Executor>),
    Fake(MailFake),
}

struct Shared {
    transport: Transport,
    default_from: Option<MailAddress>,
    connect_timeout: Duration,
    send_timeout: Duration,
    max_recipients: usize,
    max_attachment_bytes: usize,
    event_bus: MailEventBus,
}

/// 通用异步邮件客户端句柄。`clone` 共享同一个 SMTP 连接池或 `MailFake`；
/// 通过 `ctx.mailer()?` 获得的句柄自动绑定调用方截止时刻与 `AppState`（支持 `object-store` 附件流式拉取与 `templates` HTML 渲染）。
#[derive(Clone)]
pub struct Mailer {
    shared: Arc<Shared>,
    #[cfg(any(feature = "object-store", feature = "templates"))]
    state: Option<AppState>,
    deadline: Option<Instant>,
}

impl Mailer {
    /// 按 [`MailConfig`] 建立 SMTP 连接池（rustls + `ring`）。
    pub fn new(config: &MailConfig) -> PluginResult<Self> {
        Self::new_with_override(config, None)
    }

    /// 按动态多账号配置 [`MailAccountConfig`] 创建独立的 SMTP [`Mailer`] 句柄（支持密码与 `XOAUTH2`）。
    pub fn connect(account: &MailAccountConfig) -> Result<Self, MailError> {
        Self::connect_with_events(account, MailEventBus::new())
    }

    fn connect_with_events(
        account: &MailAccountConfig,
        event_bus: MailEventBus,
    ) -> Result<Self, MailError> {
        account.validate()?;
        let transport = build_smtp_transport(account)?;
        Ok(Self {
            shared: Arc::new(Shared {
                transport: Transport::Smtp(transport),
                default_from: account.from.clone(),
                connect_timeout: account.connect_timeout,
                send_timeout: account.send_timeout,
                max_recipients: account.max_recipients,
                max_attachment_bytes: account.max_attachment_bytes,
                event_bus,
            }),
            #[cfg(any(feature = "object-store", feature = "templates"))]
            state: None,
            deadline: None,
        })
    }

    pub(crate) fn new_with_override(
        config: &MailConfig,
        override_from: Option<MailAddress>,
    ) -> PluginResult<Self> {
        Self::new_with_events(config, override_from, MailEventBus::new())
    }

    pub(crate) fn new_with_events(
        config: &MailConfig,
        override_from: Option<MailAddress>,
        event_bus: MailEventBus,
    ) -> PluginResult<Self> {
        let account = MailAccountConfig::from_mail_config(config, override_from)
            .map_err(|error| PluginError::config(error.to_string()))?;
        Self::connect_with_events(&account, event_bus)
            .map_err(|error| PluginError::config(error.to_string()))
    }

    /// 以缺省配置构造直连 [`MailFake`] 的客户端，供单元测试直接传入业务服务。
    pub fn fake(fake: &MailFake) -> Self {
        Self::from_fake_with_events(
            fake.clone(),
            &MailConfig::default(),
            None,
            MailEventBus::new(),
        )
        .expect("default MailConfig is always valid")
    }

    pub(crate) fn from_fake_with_events(
        fake: MailFake,
        config: &MailConfig,
        override_from: Option<MailAddress>,
        event_bus: MailEventBus,
    ) -> PluginResult<Self> {
        let default_from = match override_from {
            Some(address) => Some(address),
            None => config
                .default_from()
                .map_err(|error| PluginError::config(error.to_string()))?,
        };
        Ok(Self {
            shared: Arc::new(Shared {
                transport: Transport::Fake(fake),
                default_from,
                connect_timeout: config.connect_timeout,
                send_timeout: config.send_timeout,
                max_recipients: config.max_recipients,
                max_attachment_bytes: config.max_attachment_bytes,
                event_bus,
            }),
            #[cfg(any(feature = "object-store", feature = "templates"))]
            state: None,
            deadline: None,
        })
    }

    /// 返回当前客户端关联的脱敏事件总线。
    pub fn event_bus(&self) -> &MailEventBus {
        &self.shared.event_bus
    }

    /// 订阅当前客户端发出的邮件发送成功/失败脱敏事件流。
    pub fn subscribe(&self) -> broadcast::Receiver<MailEvent> {
        self.shared.event_bus.subscribe()
    }

    pub(crate) fn scoped(&self, ctx: &AppCtx) -> Self {
        Self {
            shared: self.shared.clone(),
            #[cfg(any(feature = "object-store", feature = "templates"))]
            state: Some(ctx.app_state()),
            deadline: ctx.deadline(),
        }
    }

    /// 使用配置的 `mail.send_timeout`（并与 `AppCtx::deadline()` 取较短者）校验并发送邮件。
    pub async fn send(&self, message: MailMessage) -> Result<MailReceipt, MailError> {
        self.send_for(message, self.shared.send_timeout).await
    }

    /// 按显式超时 `timeout`（仍受 `AppCtx::deadline()` 约束）校验、解析附件并发送邮件。
    pub async fn send_for(
        &self,
        message: MailMessage,
        timeout: Duration,
    ) -> Result<MailReceipt, MailError> {
        let channel = if self.is_fake() { "fake" } else { "smtp" };
        let recipient_count = message
            .to
            .len()
            .saturating_add(message.cc.len())
            .saturating_add(message.bcc.len());
        #[cfg(feature = "templates")]
        let template = message.html_template.as_ref().map(|spec| spec.name.clone());
        #[cfg(not(feature = "templates"))]
        let template: Option<String> = None;

        let span = tracing::info_span!("mail.send");
        async move {
            let started = Instant::now();
            let guard = SendMetricGuard::start();
            let result = self.send_inner(message, timeout, started).await;
            let elapsed = started.elapsed();
            match result {
                Ok(receipt) => {
                    guard.finish("ok", elapsed, receipt.attachment_bytes);
                    self.shared.event_bus.record_send_result(
                        channel,
                        template,
                        receipt.recipient_count,
                        receipt.attachment_bytes,
                        "ok",
                        started,
                        false,
                    );
                    Ok(receipt)
                }
                Err(error) => {
                    let outcome = crate::mail::metrics::error_outcome(&error);
                    let elapsed_ms = kxed_utils::time::duration_ms_i64(elapsed);
                    tracing::warn!(
                        error = %error,
                        reason = outcome,
                        elapsed_ms,
                        "mail send failed"
                    );
                    guard.finish(outcome, elapsed, 0);
                    self.shared.event_bus.record_send_result(
                        channel,
                        template,
                        recipient_count,
                        0,
                        outcome,
                        started,
                        true,
                    );
                    Err(error)
                }
            }
        }
        .instrument(span)
        .await
    }

    /// 探测 SMTP 连通性（发送 NOOP 命令）；`MailFake` 模式下直接返回 `Ok(())`。
    pub async fn check_connection(&self) -> Result<(), MailError> {
        let Transport::Smtp(transport) = &self.shared.transport else {
            return Ok(());
        };
        let checked =
            tokio::time::timeout(self.shared.connect_timeout, transport.test_connection())
                .await
                .map_err(|_| MailError::Timeout {
                    reason: "smtp connection check timed out".to_owned(),
                })?;
        match checked {
            Ok(true) => Ok(()),
            Ok(false) => Err(MailError::Unavailable {
                reason: "smtp server rejected NOOP health probe".to_owned(),
            }),
            Err(error) => Err(MailError::from_smtp(&error)),
        }
    }

    /// 优雅关闭底层 SMTP 连接池；`MailFake` 模式下为空操作，可重复安全调用。
    pub async fn shutdown(&self) {
        if let Transport::Smtp(transport) = &self.shared.transport {
            transport.shutdown().await;
        }
    }

    pub(crate) fn is_fake(&self) -> bool {
        matches!(self.shared.transport, Transport::Fake(_))
    }

    async fn send_inner(
        &self,
        message: MailMessage,
        requested_timeout: Duration,
        started: Instant,
    ) -> Result<MailReceipt, MailError> {
        let total_budget = self.attempt_timeout(requested_timeout)?;
        let (prepared, attachment_bytes) = tokio::time::timeout(
            total_budget,
            message.prepare(
                self.shared.default_from.as_ref(),
                self.shared.max_recipients,
                self.shared.max_attachment_bytes,
                #[cfg(any(feature = "object-store", feature = "templates"))]
                self.state.as_ref(),
            ),
        )
        .await
        .map_err(|_| MailError::Timeout {
            reason: "mail preparation timed out".to_owned(),
        })??;
        let recipient_count = prepared.to.len() + prepared.cc.len() + prepared.bcc.len();
        let message_id = prepared.message_id.clone();
        // 即使在 Fake 模式下也执行一次真实 MIME 编码校验，保证非法构造不会在测试中漏网。
        let encoded = prepared.to_lettre_message()?;
        match &self.shared.transport {
            Transport::Fake(fake) => fake.deliver(&prepared)?,
            Transport::Smtp(transport) => {
                let remaining = total_budget.saturating_sub(started.elapsed());
                if remaining.is_zero() {
                    return Err(MailError::DeadlineExceeded);
                }
                tokio::time::timeout(remaining, transport.send(encoded))
                    .await
                    .map_err(|_| MailError::Timeout {
                        reason: "smtp send timed out".to_owned(),
                    })?
                    .map_err(|error| MailError::from_smtp(&error))?;
            }
        }
        Ok(MailReceipt {
            message_id,
            recipient_count,
            attachment_bytes,
        })
    }

    fn attempt_timeout(&self, requested: Duration) -> Result<Duration, MailError> {
        let Some(deadline) = self.deadline else {
            return Ok(requested);
        };
        let remaining = deadline.saturating_duration_since(Instant::now());
        if remaining.is_zero() {
            return Err(MailError::DeadlineExceeded);
        }
        Ok(requested.min(remaining))
    }
}

impl std::fmt::Debug for Mailer {
    fn fmt(&self, formatter: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        formatter
            .debug_struct("Mailer")
            .field("fake", &self.is_fake())
            .field("has_default_from", &self.shared.default_from.is_some())
            .field("send_timeout", &self.shared.send_timeout)
            .field("max_recipients", &self.shared.max_recipients)
            .field("max_attachment_bytes", &self.shared.max_attachment_bytes)
            .finish_non_exhaustive()
    }
}
