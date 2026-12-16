//! 入站 Webhook 验签与幂等去重原语：支持按路径参数/请求头动态加载凭据、Host 白名单、常时间密钥头/HMAC 验签与事务内幂等去重。

mod dedupe;
#[cfg(test)]
mod tests;

#[cfg(feature = "webhook-sql")]
#[cfg_attr(docsrs, doc(cfg(feature = "webhook-sql")))]
pub use dedupe::{
    claim_inbound_dedupe_in_tx, inbound_dedupe_migrations, SqlInboundDedupeStore,
    WEBHOOK_INBOUND_DEDUPE_TABLE,
};
pub use dedupe::{InboundClaimOutcome, InboundDedupeStore, MemoryInboundDedupeStore};

use super::signer::WebhookSigner;
use axum::http::header::HOST;
use axum::http::{HeaderMap, StatusCode};
use futures_util::future::BoxFuture;
use kxed_core::crypto::WebhookScheme;
use kxed_core::AppErr;
use std::collections::BTreeMap;
use std::fmt;
use std::sync::Arc;
use std::time::{Duration, UNIX_EPOCH};

/// 入站 Webhook 验签模式。
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum InboundAuthMode {
    /// 校验指定 HTTP 请求头中的共享密钥（常时间比对，如 `x-telegram-bot-api-secret-token`）。
    SecretHeader { header_name: String },
    /// 复用 [`WebhookSigner`] 执行 HMAC-SHA256 签名与时间窗校验。
    Hmac(WebhookScheme),
}

/// 动态解析出的入站 Webhook 凭据；`Debug` 输出自动脱敏，不泄露明文密钥。
#[derive(Clone)]
pub struct InboundWebhookCredential {
    secret: String,
    mode: InboundAuthMode,
    allowed_hosts: Vec<String>,
}

impl fmt::Debug for InboundWebhookCredential {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.debug_struct("InboundWebhookCredential")
            .field("mode", &self.mode)
            .field("allowed_hosts", &self.allowed_hosts)
            .field("secret", &"[redacted]")
            .finish()
    }
}

impl InboundWebhookCredential {
    /// 构造共享密钥请求头验签凭据。
    pub fn secret_header(header_name: impl Into<String>, secret: impl Into<String>) -> Self {
        Self {
            secret: secret.into(),
            mode: InboundAuthMode::SecretHeader {
                header_name: header_name.into(),
            },
            allowed_hosts: Vec::new(),
        }
    }

    /// 构造 HMAC-SHA256 验签凭据。
    pub fn hmac(scheme: WebhookScheme, secret: impl Into<String>) -> Self {
        Self {
            secret: secret.into(),
            mode: InboundAuthMode::Hmac(scheme),
            allowed_hosts: Vec::new(),
        }
    }

    /// 限制允许接收该入站 Webhook 的 `Host` 白名单（忽略端口与大小写）；为空时不限制。
    #[must_use]
    pub fn with_allowed_hosts<I, S>(mut self, hosts: I) -> Self
    where
        I: IntoIterator<Item = S>,
        S: Into<String>,
    {
        self.allowed_hosts = hosts
            .into_iter()
            .map(|h| normalize_host(&h.into()))
            .filter(|h| !h.is_empty())
            .collect();
        self
    }

    pub fn mode(&self) -> &InboundAuthMode {
        &self.mode
    }

    pub fn allowed_hosts(&self) -> &[String] {
        &self.allowed_hosts
    }
}

/// 解析入站凭据时的请求上下文（含路径、路径参数与请求头）。
#[derive(Clone, Debug)]
pub struct InboundWebhookCtx<'a> {
    pub path: &'a str,
    pub path_params: &'a BTreeMap<String, String>,
    pub headers: &'a HeaderMap,
}

/// 入站 Webhook 校验与去重错误。
#[derive(Clone, Debug, PartialEq, Eq, thiserror::Error)]
#[non_exhaustive]
pub enum InboundWebhookError {
    /// 请求 `Host` 未命中允许列表（映射 404 防探测）。
    #[error("inbound webhook host is not allowed")]
    HostNotAllowed,
    /// 未找到该路径对应的启用凭据（映射 404）。
    #[error("inbound webhook credential not found")]
    CredentialNotFound,
    /// 密钥头缺失、签名不匹配或时间窗过期（映射 401）。
    #[error("inbound webhook signature verification failed: {0}")]
    InvalidSignature(String),
    /// 去重存储或凭据加载存储失败（映射 500）。
    #[error("inbound webhook store error: {0}")]
    Store(String),
}

impl From<InboundWebhookError> for AppErr {
    fn from(error: InboundWebhookError) -> Self {
        match error {
            InboundWebhookError::HostNotAllowed => {
                AppErr::new(StatusCode::NOT_FOUND, "not found").with_code("webhook_host_denied")
            }
            InboundWebhookError::CredentialNotFound => {
                AppErr::new(StatusCode::NOT_FOUND, "webhook target not found")
                    .with_code("webhook_credential_not_found")
            }
            InboundWebhookError::InvalidSignature(_) => {
                AppErr::new(StatusCode::UNAUTHORIZED, "invalid webhook signature")
                    .with_code("webhook_signature_rejected")
            }
            InboundWebhookError::Store(detail) => {
                tracing::warn!(error = %detail, "inbound webhook store failed");
                AppErr::new(StatusCode::INTERNAL_SERVER_ERROR, "internal error")
                    .with_code("webhook_inbound_failed")
            }
        }
    }
}

/// 动态入站凭据解析器（例如按路径参数 `bot_id` 查表并解密 `webhook_secret_enc`）。
pub trait InboundWebhookSecretResolver: Send + Sync {
    fn resolve<'a>(
        &'a self,
        ctx: &'a InboundWebhookCtx<'a>,
    ) -> BoxFuture<'a, Result<Option<InboundWebhookCredential>, InboundWebhookError>>;
}

/// 组合动态凭据解析、验签与幂等去重的入站 Webhook 校验器。
pub struct InboundWebhookVerifier {
    resolver: Arc<dyn InboundWebhookSecretResolver>,
    dedupe: Option<Arc<dyn InboundDedupeStore>>,
    default_dedupe_ttl: Duration,
}

impl InboundWebhookVerifier {
    pub fn new(resolver: Arc<dyn InboundWebhookSecretResolver>) -> Self {
        Self {
            resolver,
            dedupe: None,
            default_dedupe_ttl: Duration::from_secs(7 * 24 * 3600),
        }
    }

    #[must_use]
    pub fn with_dedupe_store(mut self, store: Arc<dyn InboundDedupeStore>) -> Self {
        self.dedupe = Some(store);
        self
    }

    #[must_use]
    pub fn with_dedupe_ttl(mut self, ttl: Duration) -> Self {
        self.default_dedupe_ttl = ttl.max(Duration::from_secs(1));
        self
    }

    /// 仅解析凭据并完成 Host 与签名校验。
    pub async fn verify(
        &self,
        ctx: &InboundWebhookCtx<'_>,
        body: &[u8],
    ) -> Result<InboundWebhookCredential, InboundWebhookError> {
        let credential = self
            .resolver
            .resolve(ctx)
            .await?
            .ok_or(InboundWebhookError::CredentialNotFound)?;
        verify_inbound_webhook(ctx.headers, body, &credential)?;
        Ok(credential)
    }

    /// 解析凭据、验签并按 `(scope, event_id)` 执行幂等去重抢占；未配置去重存储时默认返回 `Claimed`。
    pub async fn verify_and_claim(
        &self,
        ctx: &InboundWebhookCtx<'_>,
        body: &[u8],
        scope: &str,
        event_id: &str,
    ) -> Result<InboundClaimOutcome, InboundWebhookError> {
        let _credential = self.verify(ctx, body).await?;
        let Some(dedupe) = &self.dedupe else {
            return Ok(InboundClaimOutcome::Claimed);
        };
        dedupe.claim(scope, event_id, self.default_dedupe_ttl).await
    }
}

/// 按当前时钟校验入站 Webhook 的 Host 白名单与签名/密钥头。
pub fn verify_inbound_webhook(
    headers: &HeaderMap,
    body: &[u8],
    credential: &InboundWebhookCredential,
) -> Result<(), InboundWebhookError> {
    let now_secs = kxed_core::clock::now()
        .duration_since(UNIX_EPOCH)
        .map_or(0, |d| d.as_secs());
    verify_inbound_webhook_at(headers, body, credential, now_secs)
}

/// 按显式 Unix 秒时间戳校验入站 Webhook，便于确定性测试时间窗防重放。
pub fn verify_inbound_webhook_at(
    headers: &HeaderMap,
    body: &[u8],
    credential: &InboundWebhookCredential,
    now_secs: u64,
) -> Result<(), InboundWebhookError> {
    if !credential.allowed_hosts.is_empty() {
        let host = headers
            .get(HOST)
            .and_then(|v| v.to_str().ok())
            .map(normalize_host)
            .unwrap_or_default();
        if !credential
            .allowed_hosts
            .iter()
            .any(|allowed| allowed == &host)
        {
            return Err(InboundWebhookError::HostNotAllowed);
        }
    }
    match &credential.mode {
        InboundAuthMode::SecretHeader { header_name } => {
            if credential.secret.is_empty() {
                return Err(InboundWebhookError::InvalidSignature(
                    "configured secret must not be empty".to_owned(),
                ));
            }
            let supplied = headers
                .get(header_name.as_str())
                .and_then(|v| v.to_str().ok())
                .ok_or_else(|| {
                    InboundWebhookError::InvalidSignature(format!("missing header `{header_name}`"))
                })?;
            if !is_constant_time_eq(supplied.as_bytes(), credential.secret.as_bytes()) {
                return Err(InboundWebhookError::InvalidSignature(
                    "secret token mismatch".to_owned(),
                ));
            }
            Ok(())
        }
        InboundAuthMode::Hmac(scheme) => {
            let signer = WebhookSigner::with_scheme(*scheme, &credential.secret)
                .map_err(|err| InboundWebhookError::InvalidSignature(err.to_string()))?;
            signer
                .verify_at(headers, body, now_secs)
                .map(|_| ())
                .map_err(|err| InboundWebhookError::InvalidSignature(err.to_string()))
        }
    }
}

/// 常时间字节切片比对：避免因提前返回泄露密钥前缀或长度差异。
pub fn is_constant_time_eq(left: &[u8], right: &[u8]) -> bool {
    let mut diff = left.len() ^ right.len();
    let max_len = left.len().max(right.len());
    for i in 0..max_len {
        let a = left.get(i).copied().unwrap_or(0);
        let b = right.get(i).copied().unwrap_or(0);
        diff |= usize::from(a ^ b);
    }
    diff == 0
}

fn normalize_host(raw: &str) -> String {
    let trimmed = raw.trim().to_ascii_lowercase();
    if let Some(rest) = trimmed.strip_prefix('[') {
        if let Some((host, _)) = rest.split_once(']') {
            return format!("[{host}]");
        }
    }
    trimmed
        .split_once(':')
        .map_or(trimmed.as_str(), |(host, _)| host)
        .to_owned()
}
