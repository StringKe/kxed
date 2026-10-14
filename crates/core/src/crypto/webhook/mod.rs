//! 入站 webhook 验签与出站签名：按来源的 [`WebhookScheme`] 解析签名头，HMAC-SHA256 覆盖原始 body，
//! 带时间戳的格式与本机时间相差超过 [`WEBHOOK_TOLERANCE`] 按过期拒绝。格式见 `crypto/README.md`。

mod config;
mod extract;
mod scheme;

#[cfg(test)]
mod scheme_tests;
#[cfg(test)]
mod tests;

pub use config::WebhooksConfig;
pub use extract::VerifiedWebhook;
pub use scheme::WebhookScheme;

use super::signer::{unix_now, SignatureError};
use super::AppConfig;
use crate::{AppCtx, AppErr};
use axum::http::HeaderMap;
use hmac::{Hmac, KeyInit, Mac};
use sha2::Sha256;
use std::fmt;
use std::sync::Arc;
use std::time::Duration;

/// 时间戳与本机时间允许的偏差，前后都算；窗口内的重放由业务按事件 id 去重。
pub const WEBHOOK_TOLERANCE: Duration = Duration::from_secs(300);
const DERIVED_SECRET_BYTES: usize = 32;
const MAX_TIMESTAMP_DIGITS: usize = 20;

/// 一个 webhook 来源：`NAME` 选配置 `webhooks.<NAME>`，也是 `kxed` 格式从 `app.key` 派生密钥的用途。
pub trait WebhookSource: Send + Sync + 'static {
    const NAME: &'static str;
}

/// 密钥为空，或 `standard_webhooks` 的密钥去掉 `whsec_` 后不是 base64。
#[derive(Clone, Copy, Debug, PartialEq, Eq, thiserror::Error)]
#[error("webhook secret must be non-empty; a standard_webhooks secret must be base64 after the optional `whsec_` prefix")]
pub struct InvalidWebhookSecret;

/// 一个来源的签名格式与密钥。第一把密钥签发，全部密钥用来验证。
#[derive(Clone)]
pub struct Webhook {
    scheme: WebhookScheme,
    secrets: Arc<[Box<[u8]>]>,
}

impl fmt::Debug for Webhook {
    fn fmt(&self, formatter: &mut fmt::Formatter<'_>) -> fmt::Result {
        formatter
            .debug_struct("Webhook")
            .field("scheme", &self.scheme)
            .field("secrets", &"[redacted]")
            .finish()
    }
}

impl Webhook {
    /// 用对方给的密钥原文建一个 `scheme` 格式的句柄，多用于测试里模拟对方投递。
    pub fn new(scheme: WebhookScheme, secret: &str) -> Result<Self, InvalidWebhookSecret> {
        let key = scheme.key(secret).ok_or(InvalidWebhookSecret)?;
        Ok(Self::with_secrets(scheme, vec![key]))
    }

    fn with_secrets(scheme: WebhookScheme, secrets: Vec<Box<[u8]>>) -> Self {
        Self {
            scheme,
            secrets: secrets.into(),
        }
    }

    pub fn scheme(&self) -> WebhookScheme {
        self.scheme
    }

    /// 按本格式给出站请求签名，返回要附加的头；`standard_webhooks` 另生成一个随机的 `webhook-id`。
    pub fn sign(&self, body: &[u8]) -> HeaderMap {
        self.sign_at(body, unix_now(), &message_id())
    }

    /// 校验原始 body 与签名头；先验签名再看时间窗，时间戳不能被改写来延长有效期。
    pub fn verify(&self, headers: &HeaderMap, body: &[u8]) -> Result<(), SignatureError> {
        self.verify_at(headers, body, unix_now()).map(drop)
    }

    pub(in crate::crypto) fn sign_at(&self, body: &[u8], timestamp: u64, id: &str) -> HeaderMap {
        let timestamp = timestamp.to_string();
        let prefix = self.scheme.signed_prefix(&timestamp, id);
        let tag = mac(&self.secrets[0], &prefix, body).finalize().into_bytes();
        self.scheme.signed_headers(&timestamp, id, &tag)
    }

    /// 验过时返回签发时刻；`github` 格式没有时间戳，返回 `None`。
    pub(in crate::crypto) fn verify_at(
        &self,
        headers: &HeaderMap,
        body: &[u8],
        now: u64,
    ) -> Result<Option<u64>, SignatureError> {
        let signed = self.scheme.parse(headers)?;
        let matched = self.secrets.iter().any(|secret| {
            let mac = mac(secret, &signed.prefix, body);
            signed
                .tags
                .iter()
                .any(|tag| mac.clone().verify_slice(tag).is_ok())
        });
        if !matched {
            return Err(SignatureError::Invalid);
        }
        let Some(timestamp) = signed.timestamp else {
            return Ok(None);
        };
        let issued = parse_timestamp(timestamp).ok_or(SignatureError::Invalid)?;
        if issued.abs_diff(now) > WEBHOOK_TOLERANCE.as_secs() {
            return Err(SignatureError::Expired);
        }
        Ok(Some(issued))
    }
}

/// 写了 `webhooks.<NAME>.secret` 时用它与 `previous_secrets`；`kxed` 格式没写时从 `app.key` 与 `app.previous_keys`
/// 按用途 `webhook <NAME>` 派生，两者都没有返回 500 `app_key_missing`。其他格式缺密钥在配置校验时就失败。
pub(super) fn resolve<S: WebhookSource>(ctx: &AppCtx) -> Result<Webhook, AppErr> {
    let webhooks = ctx.config::<WebhooksConfig>().map_err(AppErr::internal)?;
    let source = webhooks.source(S::NAME);
    let scheme = source.map_or(WebhookScheme::Kxed, |source| source.scheme);
    let secrets = match source.map(|source| source.keys()) {
        Some(keys) if !keys.is_empty() => keys,
        _ => derived_secrets(ctx, S::NAME)?,
    };
    Ok(Webhook::with_secrets(scheme, secrets))
}

fn derived_secrets(ctx: &AppCtx, name: &str) -> Result<Vec<Box<[u8]>>, AppErr> {
    let app = ctx.config::<AppConfig>().map_err(AppErr::internal)?;
    let purpose = format!("webhook {name}");
    let secrets: Vec<Box<[u8]>> = app
        .keys()
        .map(|key| {
            let mut secret = [0; DERIVED_SECRET_BYTES];
            key.derive(&purpose, &mut secret);
            secret.into()
        })
        .collect();
    if secrets.is_empty() {
        return Err(AppErr::internal(format!(
            "webhook `{name}` has no secret; set webhooks.{name}.secret or app.key"
        ))
        .with_code("app_key_missing"));
    }
    Ok(secrets)
}

fn mac(secret: &[u8], prefix: &str, body: &[u8]) -> Hmac<Sha256> {
    Hmac::<Sha256>::new_from_slice(secret)
        .expect("HMAC accepts keys of any length")
        .chain_update(prefix.as_bytes())
        .chain_update(body)
}

fn message_id() -> String {
    let mut bytes = [0; 16];
    getrandom::fill(&mut bytes).expect("operating system random source");
    format!("msg_{}", const_hex::encode(bytes))
}

/// 只收十进制数字，`+5` 与前后空白不算时间戳。
fn parse_timestamp(text: &str) -> Option<u64> {
    if text.is_empty()
        || text.len() > MAX_TIMESTAMP_DIGITS
        || !text.bytes().all(|byte| byte.is_ascii_digit())
    {
        return None;
    }
    text.parse().ok()
}
