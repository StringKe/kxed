//! 厂商无关的短信发送抽象与 Outbox 通知通道桥接。
//! 同步 OTP 场景直调 [`SmsProvider::send`] 或 [`SmsChannel::send`]，异步通知经 [`SmsChannel<P>`] 走 `NotifyPlugin` Outbox；`Uncertain` 严禁触发重试。

mod channel;
mod error;
mod message;
mod receipt;
mod router;
#[cfg(test)]
mod router_tests;
#[cfg(test)]
mod tests;

pub use channel::SmsChannel;
pub use error::SmsError;
pub use message::SmsMessage;
pub use receipt::{
    SmsCapabilities, SmsDeliveryReceipt, SmsDeliveryReport, SmsDeliveryStatus, SmsReceiptResolver,
    SmsReportFuture, SmsReportOutcome,
};
pub use router::{SmsAttemptTrace, SmsDispatchResult, SmsRouter};

use kxed_core::plugin::PluginDeclaration;
use kxed_core::AppCtx;
use serde::{Deserialize, Serialize};
use std::future::Future;
use std::pin::Pin;
use std::sync::Arc;
use std::time::Duration;

pub type SmsSendFuture<'a> =
    Pin<Box<dyn Future<Output = Result<SmsOutcome, SmsError>> + Send + 'a>>;

/// 短信网关已受理发送后的回执信息。
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct SmsReceipt {
    pub provider: String,
    pub message_id: String,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub segments: Option<u32>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub status: Option<String>,
}

impl SmsReceipt {
    pub fn new(provider: impl Into<String>, message_id: impl Into<String>) -> Self {
        Self {
            provider: provider.into(),
            message_id: message_id.into(),
            segments: None,
            status: None,
        }
    }

    #[must_use]
    pub fn with_segments(mut self, segments: u32) -> Self {
        self.segments = Some(segments);
        self
    }

    #[must_use]
    pub fn with_status(mut self, status: impl Into<String>) -> Self {
        self.status = Some(status.into());
        self
    }
}

/// 短信单次投递的三态结局：已受理、明确拒绝（区分是否可重试）或结局不确定（绝不自动重发）。
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum SmsOutcome {
    Accepted(SmsReceipt),
    Rejected {
        provider_code: Option<String>,
        reason: String,
        retryable: bool,
        retry_after: Option<Duration>,
    },
    Uncertain {
        reason: String,
    },
}

impl SmsOutcome {
    pub fn accepted(receipt: SmsReceipt) -> Self {
        Self::Accepted(receipt)
    }

    pub fn rejected_permanent(reason: impl Into<String>) -> Self {
        Self::Rejected {
            provider_code: None,
            reason: reason.into(),
            retryable: false,
            retry_after: None,
        }
    }

    pub fn rejected_retryable(reason: impl Into<String>) -> Self {
        Self::Rejected {
            provider_code: None,
            reason: reason.into(),
            retryable: true,
            retry_after: None,
        }
    }

    pub fn rejected_retry_after(delay: Duration, reason: impl Into<String>) -> Self {
        Self::Rejected {
            provider_code: None,
            reason: reason.into(),
            retryable: true,
            retry_after: Some(delay),
        }
    }

    pub fn uncertain(reason: impl Into<String>) -> Self {
        Self::Uncertain {
            reason: reason.into(),
        }
    }

    #[must_use]
    pub fn with_provider_code(mut self, code: impl Into<String>) -> Self {
        if let Self::Rejected { provider_code, .. } = &mut self {
            *provider_code = Some(code.into());
        }
        self
    }
}

/// 厂商无关的短信提供商契约（如 ITNIO、Twilio、阿里云短信等均可实现此 trait）。
pub trait SmsProvider: Send + Sync + 'static {
    fn name(&self) -> &str;

    fn declare(&self, _dependencies: &mut PluginDeclaration) {}

    fn send<'a>(&'a self, ctx: &'a AppCtx, message: &'a SmsMessage) -> SmsSendFuture<'a>;
}

impl<P: SmsProvider + ?Sized> SmsProvider for Arc<P> {
    fn name(&self) -> &str {
        (**self).name()
    }

    fn declare(&self, dependencies: &mut PluginDeclaration) {
        (**self).declare(dependencies);
    }

    fn send<'a>(&'a self, ctx: &'a AppCtx, message: &'a SmsMessage) -> SmsSendFuture<'a> {
        (**self).send(ctx, message)
    }
}
