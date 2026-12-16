use super::SmsError;
use jiff::Timestamp;
use kxed_core::AppCtx;
use serde::{Deserialize, Serialize};
use std::fmt;
use std::future::Future;
use std::pin::Pin;
use std::sync::Arc;

pub type SmsReportFuture<'a> =
    Pin<Box<dyn Future<Output = Result<SmsDeliveryReport, SmsError>> + Send + 'a>>;

/// 短信通道的可选能力声明。
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
pub struct SmsCapabilities {
    pub delivery_report: bool,
    pub pushed_receipts: bool,
    pub template_params: bool,
}

/// 短信投递回执状态。
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Hash, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
#[non_exhaustive]
pub enum SmsDeliveryStatus {
    Delivered,
    Pending,
    Failed,
    #[default]
    Unknown,
}

impl SmsDeliveryStatus {
    #[must_use]
    pub const fn as_str(self) -> &'static str {
        match self {
            Self::Delivered => "delivered",
            Self::Pending => "pending",
            Self::Failed => "failed",
            Self::Unknown => "unknown",
        }
    }
}

impl fmt::Display for SmsDeliveryStatus {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str(self.as_str())
    }
}

/// 主动查询投递报告的结果分类。
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Hash, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
#[non_exhaustive]
pub enum SmsReportOutcome {
    Found,
    NotFound,
    #[default]
    Unresolved,
}

impl SmsReportOutcome {
    #[must_use]
    pub const fn as_str(self) -> &'static str {
        match self {
            Self::Found => "found",
            Self::NotFound => "not_found",
            Self::Unresolved => "unresolved",
        }
    }
}

impl fmt::Display for SmsReportOutcome {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str(self.as_str())
    }
}

/// 主动查询单条短信的标准化投递报告。
#[derive(Clone, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
#[non_exhaustive]
pub struct SmsDeliveryReport {
    pub outcome: SmsReportOutcome,
    pub status: SmsDeliveryStatus,
    pub provider_message_id: String,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub failure_code: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub fee_amount: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub fee_currency: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub billed_units: Option<u16>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub reported_at: Option<Timestamp>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub raw_payload: Option<String>,
}

impl SmsDeliveryReport {
    #[must_use]
    pub fn found(provider_message_id: impl Into<String>, status: SmsDeliveryStatus) -> Self {
        Self {
            outcome: SmsReportOutcome::Found,
            status,
            provider_message_id: provider_message_id.into(),
            ..Self::default()
        }
    }

    #[must_use]
    pub fn not_found(provider_message_id: impl Into<String>) -> Self {
        Self {
            outcome: SmsReportOutcome::NotFound,
            status: SmsDeliveryStatus::Unknown,
            provider_message_id: provider_message_id.into(),
            ..Self::default()
        }
    }

    #[must_use]
    pub fn unresolved(provider_message_id: impl Into<String>) -> Self {
        Self {
            outcome: SmsReportOutcome::Unresolved,
            status: SmsDeliveryStatus::Unknown,
            provider_message_id: provider_message_id.into(),
            ..Self::default()
        }
    }
}

/// 上游推送的标准化投递回执条目。
#[derive(Clone, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
#[non_exhaustive]
pub struct SmsDeliveryReceipt {
    pub channel: String,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub reference: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub provider_message_id: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub destination: Option<String>,
    pub status: SmsDeliveryStatus,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub provider_status: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub reason: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub fee_amount: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub fee_currency: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub billed_units: Option<u16>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub reported_at: Option<Timestamp>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub raw_payload: Option<String>,
}

impl SmsDeliveryReceipt {
    #[must_use]
    pub fn new(channel: impl Into<String>, status: SmsDeliveryStatus) -> Self {
        Self {
            channel: channel.into(),
            status,
            ..Self::default()
        }
    }
}

/// 协议无关的短信回执查询与推送回执解析扩展契约。
pub trait SmsReceiptResolver: Send + Sync + 'static {
    fn capabilities(&self) -> SmsCapabilities;

    fn query_report<'a>(
        &'a self,
        _ctx: &'a AppCtx,
        _provider_message_id: &'a str,
    ) -> SmsReportFuture<'a> {
        Box::pin(std::future::ready(Err(SmsError::ProviderFailed(
            "delivery report unsupported".to_owned(),
        ))))
    }

    fn parse_receipts(&self, _raw_body: &str) -> Result<Vec<SmsDeliveryReceipt>, SmsError> {
        Err(SmsError::ProviderFailed(
            "pushed receipt parsing unsupported".to_owned(),
        ))
    }
}

impl<R: SmsReceiptResolver + ?Sized> SmsReceiptResolver for Arc<R> {
    fn capabilities(&self) -> SmsCapabilities {
        (**self).capabilities()
    }

    fn query_report<'a>(
        &'a self,
        ctx: &'a AppCtx,
        provider_message_id: &'a str,
    ) -> SmsReportFuture<'a> {
        (**self).query_report(ctx, provider_message_id)
    }

    fn parse_receipts(&self, raw_body: &str) -> Result<Vec<SmsDeliveryReceipt>, SmsError> {
        (**self).parse_receipts(raw_body)
    }
}
