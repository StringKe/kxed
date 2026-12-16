//! 出站 Webhook 投递钩子：动态签名密钥解析与投递前实时授权检查。

use super::signer::WebhookSigner;
use super::types::{WebhookOutboxError, WebhookOutboxRecord};
use futures_util::future::BoxFuture;
use std::time::Duration;

/// 投递前实时授权检查结论：每次外呼（含重试）均实时执行，不跨轮缓存。
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum WebhookAuthDecision {
    /// 允许正常签名并投递。
    Allow,
    /// 订阅或目标授权已吊销：禁止发出请求，立即移入死信终态且不重试。
    Revoked { reason: String },
    /// 鉴权源暂不可用（如数据库短暂波动）：按指定退避重排并阻塞同道后续记录，绝不误判为吊销。
    Defer {
        retry_after: Duration,
        reason: String,
    },
}

impl WebhookAuthDecision {
    pub fn allow() -> Self {
        Self::Allow
    }

    pub fn revoked(reason: impl Into<String>) -> Self {
        Self::Revoked {
            reason: reason.into(),
        }
    }

    pub fn defer(retry_after: Duration, reason: impl Into<String>) -> Self {
        Self::Defer {
            retry_after: retry_after.max(Duration::from_millis(10)),
            reason: reason.into(),
        }
    }
}

/// 投递前实时授权检查钩子（例如核验订阅启停状态、调用方目标权限或生效时间边界）。
pub trait WebhookDeliveryAuthorizer: Send + Sync {
    fn authorize<'a>(
        &'a self,
        record: &'a WebhookOutboxRecord,
    ) -> BoxFuture<'a, WebhookAuthDecision>;
}

/// 按记录动态解析出站签名器（例如订阅级密钥 -> 客户级密钥 -> 默认全局密钥）。
pub trait WebhookSignerResolver: Send + Sync {
    fn resolve<'a>(
        &'a self,
        record: &'a WebhookOutboxRecord,
    ) -> BoxFuture<'a, Result<WebhookSigner, WebhookOutboxError>>;
}
