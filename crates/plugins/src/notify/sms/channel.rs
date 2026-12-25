use super::{SmsError, SmsMessage, SmsOutcome, SmsProvider};
use crate::notify::{ChannelDelivery, ChannelOutcome, NotifyChannel};
use kxed_core::AppCtx;
use kxed_core::plugin::PluginDeclaration;
use std::fmt;
use std::future::Future;
use std::pin::Pin;
use std::sync::Arc;

type UncertainHandler = dyn Fn(
        AppCtx,
        SmsMessage,
        String,
        Option<ChannelDelivery>,
    ) -> Pin<Box<dyn Future<Output = ()> + Send>>
    + Send
    + Sync;

/// 将厂商无关的 [`SmsProvider`] 桥接为 `NotifyPlugin` 异步通道的适配器。
/// `Accepted` 记为 `Delivered`；`Rejected(retryable = true)` 按退避或 `Retry-After` 重试；`Rejected(retryable = false)` 与 `Uncertain` 均直接移入死信，绝不对 `Uncertain` 触发重试。
pub struct SmsChannel<P> {
    provider: P,
    default_sender: Option<String>,
    on_uncertain: Option<Arc<UncertainHandler>>,
}

impl<P: Clone> Clone for SmsChannel<P> {
    fn clone(&self) -> Self {
        Self {
            provider: self.provider.clone(),
            default_sender: self.default_sender.clone(),
            on_uncertain: self.on_uncertain.clone(),
        }
    }
}

impl<P: SmsProvider> fmt::Debug for SmsChannel<P> {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.debug_struct("SmsChannel")
            .field("provider", &self.provider.name())
            .field("default_sender", &self.default_sender)
            .finish_non_exhaustive()
    }
}

impl<P: SmsProvider> SmsChannel<P> {
    pub fn new(provider: P) -> Self {
        Self {
            provider,
            default_sender: None,
            on_uncertain: None,
        }
    }

    pub fn provider(&self) -> &P {
        &self.provider
    }

    /// 配置缺省发件人标识（Sender ID / 签名）；消息体未显式填写 `sender` 时自动补入。
    #[must_use]
    pub fn with_default_sender(mut self, sender: impl Into<String>) -> Self {
        self.default_sender = Some(sender.into());
        self
    }

    /// 注册 `Uncertain` 结局回调，供业务记录人工对账或告警而不触发自动重发。
    #[must_use]
    pub fn on_uncertain<F, Fut>(mut self, callback: F) -> Self
    where
        F: Fn(AppCtx, SmsMessage, String, Option<ChannelDelivery>) -> Fut + Send + Sync + 'static,
        Fut: Future<Output = ()> + Send + 'static,
    {
        self.on_uncertain = Some(Arc::new(move |ctx, msg, reason, delivery| {
            Box::pin(callback(ctx, msg, reason, delivery))
        }));
        self
    }

    /// 同步发送单条短信（适用于验证码 OTP 等低延迟直发场景），直接返回三态 [`SmsOutcome`]。
    pub async fn send(
        &self,
        ctx: &AppCtx,
        mut message: SmsMessage,
    ) -> Result<SmsOutcome, SmsError> {
        if message.sender.is_none() {
            message.sender = self.default_sender.clone();
        }
        message.validate()?;
        let outcome = self.provider.send(ctx, &message).await?;
        if let SmsOutcome::Uncertain { ref reason } = outcome {
            self.notify_uncertain(ctx, message, reason.clone(), None)
                .await;
        }
        Ok(outcome)
    }

    async fn notify_uncertain(
        &self,
        ctx: &AppCtx,
        message: SmsMessage,
        reason: String,
        delivery: Option<ChannelDelivery>,
    ) {
        if let Some(handler) = &self.on_uncertain {
            handler(ctx.clone(), message, reason, delivery).await;
        }
    }
}

impl<P: SmsProvider> NotifyChannel for SmsChannel<P> {
    type Error = SmsError;

    fn declare(&self, dependencies: &mut PluginDeclaration) {
        self.provider.declare(dependencies);
    }

    async fn deliver(&self, ctx: &AppCtx, delivery: &ChannelDelivery) -> Result<(), SmsError> {
        self.deliver_outcome(ctx, delivery).await.map(|_| ())
    }

    async fn deliver_outcome(
        &self,
        ctx: &AppCtx,
        delivery: &ChannelDelivery,
    ) -> Result<ChannelOutcome, SmsError> {
        let mut message: SmsMessage =
            serde_json::from_value(delivery.body.clone()).map_err(|error| {
                SmsError::InvalidRequest(format!("invalid sms channel payload: {error}"))
            })?;
        if message.sender.is_none() {
            message.sender = self.default_sender.clone();
        }
        if message.idempotency_key.is_none() {
            message.idempotency_key = Some(format!("notify-{}", delivery.outbox_id));
        }
        message.validate()?;

        match self.provider.send(ctx, &message).await? {
            SmsOutcome::Accepted(_receipt) => Ok(ChannelOutcome::Delivered),
            SmsOutcome::Rejected {
                provider_code,
                reason,
                retryable: true,
                retry_after: Some(delay),
            } => {
                let detail = match provider_code {
                    Some(code) => format!("sms rate limited ({code}): {reason}"),
                    None => format!("sms rate limited: {reason}"),
                };
                Ok(ChannelOutcome::retry_after(delay, detail))
            }
            SmsOutcome::Rejected {
                provider_code,
                reason,
                retryable: true,
                retry_after: None,
            } => Err(SmsError::Unavailable {
                provider_code,
                reason,
            }),
            SmsOutcome::Rejected {
                provider_code,
                reason,
                retryable: false,
                ..
            } => Err(SmsError::Rejected {
                provider_code,
                reason,
            }),
            SmsOutcome::Uncertain { reason } => {
                self.notify_uncertain(ctx, message, reason.clone(), Some(delivery.clone()))
                    .await;
                // Uncertain 严禁返回 Retry/RetryAfter；SmsError::Uncertain 为 Settled，直接进死信等待对账。
                Err(SmsError::Uncertain { reason })
            }
        }
    }
}
