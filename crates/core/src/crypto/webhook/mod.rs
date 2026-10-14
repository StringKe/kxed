//! 入站 webhook 验签与出站签名：HMAC-SHA256 覆盖 `{timestamp}.{body}`，签名头写 `sha256=<hex>`，
//! 时间戳头是 Unix 秒，与本机时间相差超过 [`WEBHOOK_TOLERANCE`] 的请求按过期拒绝。格式见 `crypto/README.md`。

mod config;
mod extract;

#[cfg(test)]
mod tests;

pub use config::WebhooksConfig;
pub use extract::VerifiedWebhook;

use super::signer::{unix_now, SignatureError};
use super::AppConfig;
use crate::{AppCtx, AppErr, ExposeSecret};
use axum::http::{HeaderMap, HeaderName, HeaderValue};
use hmac::{Hmac, KeyInit, Mac};
use sha2::Sha256;
use std::fmt;
use std::sync::Arc;
use std::time::Duration;

/// 时间戳与本机时间允许的偏差，前后都算；窗口内的重放由业务按事件 id 去重。
pub const WEBHOOK_TOLERANCE: Duration = Duration::from_secs(300);
const SCHEME: &str = "sha256=";
const DERIVED_SECRET_BYTES: usize = 32;
const MAX_TIMESTAMP_DIGITS: usize = 20;

/// 一个 webhook 来源：`NAME` 选配置 `webhooks.<NAME>`，没写 `secret` 时也是从 `app.key` 派生密钥的用途。
pub trait WebhookSource: Send + Sync + 'static {
    const NAME: &'static str;
}

/// 一个来源的密钥与头名。第一把密钥签发，全部密钥用来验证。
#[derive(Clone)]
pub struct Webhook {
    secrets: Arc<[Box<[u8]>]>,
    signature_header: HeaderName,
    timestamp_header: HeaderName,
}

impl fmt::Debug for Webhook {
    fn fmt(&self, formatter: &mut fmt::Formatter<'_>) -> fmt::Result {
        formatter
            .debug_struct("Webhook")
            .field("secrets", &"[redacted]")
            .field("signature_header", &self.signature_header)
            .field("timestamp_header", &self.timestamp_header)
            .finish()
    }
}

impl Webhook {
    /// 用对方给的共享密钥，头名取缺省的 `Webhook-Signature` 与 `Webhook-Timestamp`。
    pub fn new(secret: impl AsRef<[u8]>) -> Self {
        Self::with_secrets(
            vec![secret.as_ref().into()],
            config::signature_header(),
            config::timestamp_header(),
        )
    }

    fn with_secrets(
        secrets: Vec<Box<[u8]>>,
        signature_header: HeaderName,
        timestamp_header: HeaderName,
    ) -> Self {
        Self {
            secrets: secrets.into(),
            signature_header,
            timestamp_header,
        }
    }

    /// 给出站请求签名，返回要附加的签名头与时间戳头。
    pub fn sign(&self, body: &[u8]) -> HeaderMap {
        self.sign_at(body, unix_now())
    }

    /// 校验原始 body 与两个头；先验签名再看时间窗，时间戳不能被改写来延长有效期。
    pub fn verify(&self, headers: &HeaderMap, body: &[u8]) -> Result<(), SignatureError> {
        self.verify_at(headers, body, unix_now())
    }

    pub(in crate::crypto) fn sign_at(&self, body: &[u8], timestamp: u64) -> HeaderMap {
        let timestamp = timestamp.to_string();
        let tag = mac(&self.secrets[0], &timestamp, body)
            .finalize()
            .into_bytes();
        let signature = format!("{SCHEME}{}", const_hex::encode(tag));
        let mut headers = HeaderMap::with_capacity(2);
        headers.insert(
            self.signature_header.clone(),
            HeaderValue::try_from(signature).expect("hex signature is a valid header value"),
        );
        headers.insert(
            self.timestamp_header.clone(),
            HeaderValue::try_from(timestamp).expect("decimal timestamp is a valid header value"),
        );
        headers
    }

    pub(in crate::crypto) fn verify_at(
        &self,
        headers: &HeaderMap,
        body: &[u8],
        now: u64,
    ) -> Result<(), SignatureError> {
        let timestamp = single(headers, &self.timestamp_header)?;
        let tag = single(headers, &self.signature_header)?
            .strip_prefix(SCHEME)
            .and_then(|hex| const_hex::decode_to_array::<_, 32>(hex).ok())
            .ok_or(SignatureError::Invalid)?;
        if !self
            .secrets
            .iter()
            .any(|secret| mac(secret, timestamp, body).verify_slice(&tag).is_ok())
        {
            return Err(SignatureError::Invalid);
        }
        let issued = parse_timestamp(timestamp).ok_or(SignatureError::Invalid)?;
        if issued.abs_diff(now) > WEBHOOK_TOLERANCE.as_secs() {
            return Err(SignatureError::Expired);
        }
        Ok(())
    }
}

/// `webhooks.<NAME>.secret` 写了只用它；没写时从 `app.key` 与 `app.previous_keys` 按用途 `webhook <NAME>` 派生，两者都没有返回 500 `app_key_missing`。
pub(super) fn resolve<S: WebhookSource>(ctx: &AppCtx) -> Result<Webhook, AppErr> {
    let webhooks = ctx.config::<WebhooksConfig>().map_err(AppErr::internal)?;
    let source = webhooks.source(S::NAME);
    let signature_header = source.map_or_else(config::signature_header, |source| {
        source.signature_header.clone()
    });
    let timestamp_header = source.map_or_else(config::timestamp_header, |source| {
        source.timestamp_header.clone()
    });
    let secrets = match source.and_then(|source| source.secret.as_ref()) {
        Some(secret) => vec![secret.expose_secret().as_bytes().into()],
        None => derived_secrets(ctx, S::NAME)?,
    };
    Ok(Webhook::with_secrets(
        secrets,
        signature_header,
        timestamp_header,
    ))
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

fn mac(secret: &[u8], timestamp: &str, body: &[u8]) -> Hmac<Sha256> {
    Hmac::<Sha256>::new_from_slice(secret)
        .expect("HMAC accepts keys of any length")
        .chain_update(timestamp.as_bytes())
        .chain_update(b".")
        .chain_update(body)
}

/// 同名头出现多次时拒绝，不猜哪一个是发送方写的。
fn single<'h>(headers: &'h HeaderMap, name: &HeaderName) -> Result<&'h str, SignatureError> {
    let mut values = headers.get_all(name).iter();
    match (values.next(), values.next()) {
        (Some(value), None) => value.to_str().map_err(|_| SignatureError::Invalid),
        _ => Err(SignatureError::Invalid),
    }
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
