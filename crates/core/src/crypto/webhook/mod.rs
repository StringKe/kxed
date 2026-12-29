//! 入站 webhook 验签与出站签名：按来源的 [`WebhookScheme`] 解析签名头，HMAC-SHA256 覆盖原始 body，带时间戳的格式与本机时间相差超过 [`WEBHOOK_TOLERANCE`] 按过期拒绝。格式见 `docs/reference/CRYPTO.md`。

mod config;
mod extract;
mod registry;
mod scheme;

#[cfg(test)]
mod registry_tests;
#[cfg(test)]
mod scheme_tests;
#[cfg(test)]
mod tests;

pub use config::WebhooksConfig;
pub use extract::VerifiedWebhook;
pub use registry::WebhookSources;
pub use scheme::WebhookScheme;
use scheme::single;

use super::AppConfig;
use super::signer::{SignatureError, unix_now};
use crate::http::{HeaderMap, HeaderValue};
use crate::{AppCtx, AppErr, CallFailure, ConfigError, ConfigRepository, FailureClass};
use kxed_utils::crypto::{fill_random_bytes, hmac_sha256, is_constant_time_eq, sha256_hex};
use std::fmt;
use std::sync::Arc;
use std::time::Duration;

/// 时间戳与本机时间允许的偏差，前后都算；窗口内的重放用 [`VerifiedWebhook::replay_key`] 去重。
pub const WEBHOOK_TOLERANCE: Duration = Duration::from_secs(300);
/// `github` 格式没有时间窗，同一份投递永远验得过；去重键只能保留有界的时长。
pub const UNTIMED_REPLAY_RETENTION: Duration = Duration::from_secs(72 * 3_600);
const DERIVED_SECRET_BYTES: usize = 32;
const MAX_TIMESTAMP_DIGITS: usize = 20;

/// 一个 webhook 来源：`NAME` 选配置 `webhooks.<NAME>`，也是 `kxed` 格式从 `app.key` 派生密钥的用途；`SCHEME` 是对方的签名格式。
pub trait WebhookSource: Send + Sync + 'static {
    const NAME: &'static str;
    const SCHEME: WebhookScheme = WebhookScheme::Kxed;
}

/// 密钥为空或缺失（`kxed` 以外的格式没配 `secret`），或 `standard_webhooks` 的密钥去掉 `whsec_` 后不是 base64。
#[derive(Clone, Copy, Debug, PartialEq, Eq, thiserror::Error)]
#[error(
    "webhook secret is missing or invalid: every scheme other than kxed needs webhooks.<name>.secret, and a standard_webhooks secret must be base64 after the optional `whsec_` prefix"
)]
#[non_exhaustive]
pub struct WebhookSecretError;

impl CallFailure for WebhookSecretError {
    fn code(&self) -> &'static str {
        "webhook_invalid_secret"
    }

    fn class(&self) -> FailureClass {
        FailureClass::Settled
    }
}

/// 密钥由应用配置或代码给出，错在服务端：500，响应不回显密钥。
impl From<WebhookSecretError> for AppErr {
    #[track_caller]
    fn from(error: WebhookSecretError) -> Self {
        AppErr::internal(error)
            .with_code(error.code())
            .with_failure(&error)
    }
}

/// 验过的一次投递：签发时刻（`github` 格式为 `None`）与去重摘要；有已签的消息 id 时只摘要 id，对方重投同一消息时不变，否则摘要整个 MAC 输入（签名前缀加 body）。
pub(super) struct Delivery {
    pub(super) issued: Option<u64>,
    pub(super) digest: String,
}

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
    pub fn new(scheme: WebhookScheme, secret: &str) -> Result<Self, WebhookSecretError> {
        let key = scheme.key(secret).ok_or(WebhookSecretError)?;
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

    /// 按指定时间戳与消息 ID 生成签名头，便于确定性测试与自定义出站签名控制。
    pub fn sign_at(&self, body: &[u8], timestamp: u64, id: &str) -> HeaderMap {
        if let Some(header) = self.scheme.shared_header() {
            let token = String::from_utf8_lossy(&self.secrets[0]);
            let mut headers = HeaderMap::with_capacity(1);
            if let Ok(value) = HeaderValue::try_from(token.as_ref()) {
                headers.insert(header, value);
            }
            return headers;
        }
        let timestamp = timestamp.to_string();
        let prefix = self.scheme.signed_prefix(&timestamp, id);
        let tag = mac(&self.secrets[0], &prefix, body);
        self.scheme.signed_headers(&timestamp, id, &tag)
    }

    /// 按指定当前时刻校验签名与时间窗，返回签发时刻；`github` 格式没有时间戳，返回 `None`。
    pub fn verify_at(
        &self,
        headers: &HeaderMap,
        body: &[u8],
        now: u64,
    ) -> Result<Option<u64>, SignatureError> {
        self.delivery_at(headers, body, now)
            .map(|delivery| delivery.issued)
    }

    pub(super) fn delivery_at(
        &self,
        headers: &HeaderMap,
        body: &[u8],
        now: u64,
    ) -> Result<Delivery, SignatureError> {
        if let Some(header) = self.scheme.shared_header() {
            return self.shared_token_at(headers, body, header);
        }
        let signed = self.scheme.parse(headers)?;
        let matched = self.secrets.iter().any(|secret| {
            let expected = mac(secret, &signed.prefix, body);
            signed
                .tags
                .iter()
                .any(|tag| is_constant_time_eq(&expected, tag))
        });
        if !matched {
            return Err(SignatureError::Invalid);
        }
        let digest = match signed.id {
            Some(id) => digest("id.", id.as_bytes()),
            None => digest(&signed.prefix, body),
        };
        let Some(timestamp) = signed.timestamp else {
            return Ok(Delivery {
                issued: None,
                digest,
            });
        };
        let issued = parse_timestamp(timestamp).ok_or(SignatureError::Invalid)?;
        if issued.abs_diff(now) > WEBHOOK_TOLERANCE.as_secs() {
            return Err(SignatureError::Expired);
        }
        Ok(Delivery {
            issued: Some(issued),
            digest,
        })
    }

    /// 共享 token 只比较头与密钥原文，用常量时间比较，长度不同直接拒绝。
    /// 没有签名覆盖 body 与时间戳，重放键只能取 body 摘要，去重由应用按业务 id 做。
    fn shared_token_at(
        &self,
        headers: &HeaderMap,
        body: &[u8],
        header: &str,
    ) -> Result<Delivery, SignatureError> {
        let token = single(headers, header)?;
        let matched = self
            .secrets
            .iter()
            .any(|secret| is_constant_time_eq(secret, token.as_bytes()));
        if !matched {
            return Err(SignatureError::Invalid);
        }
        Ok(Delivery {
            issued: None,
            digest: digest("", body),
        })
    }
}

/// 按配置建不出来源句柄：配置本身无效、密钥缺失或解不开、`kxed` 格式既没有 `secret` 也没有 `app.key`；消息不含密钥原文。
#[derive(Debug, thiserror::Error)]
#[non_exhaustive]
pub enum WebhookConfigError {
    #[error(transparent)]
    Config(#[from] ConfigError),
    #[error(transparent)]
    Secret(#[from] WebhookSecretError),
    #[error("webhook `{0}` has no secret; set webhooks.{0}.secret or app.key")]
    AppKeyMissing(&'static str),
}

/// 请求里的配置错误都在服务端：500，code 分别是 `webhook_invalid_secret` 与 `app_key_missing`。
impl From<WebhookConfigError> for AppErr {
    #[track_caller]
    fn from(error: WebhookConfigError) -> Self {
        match error {
            WebhookConfigError::Config(error) => AppErr::from(error),
            WebhookConfigError::Secret(error) => error.into(),
            missing @ WebhookConfigError::AppKeyMissing(_) => {
                AppErr::wiring(missing).with_code("app_key_missing")
            }
        }
    }
}

impl Webhook {
    /// 按配置建来源 `S` 的句柄，与 `ctx.webhook::<S>()`、`VerifiedWebhook<S>` 同一判定；`App::webhook::<S>()` 在预检与 `start` 里调用它。
    pub fn configured<S: WebhookSource>(
        config: &ConfigRepository,
    ) -> Result<Self, WebhookConfigError> {
        let webhooks = config.config::<WebhooksConfig>()?;
        from_config::<S>(&webhooks, || config.config::<AppConfig>())
    }
}

pub(super) fn resolve<S: WebhookSource>(ctx: &AppCtx) -> Result<Webhook, AppErr> {
    registry::warn_unregistered::<S>(ctx);
    let webhooks = ctx.config::<WebhooksConfig>()?;
    Ok(from_config::<S>(&webhooks, || ctx.config::<AppConfig>())?)
}

/// 格式取 `S::SCHEME`。写了 `secret` 时用它与 `previous_secrets`；`kxed` 格式没写时从 `app.key` 与 `app.previous_keys` 按用途 `webhook <NAME>` 派生；其他格式缺密钥或解不开是 [`WebhookSecretError`]。
fn from_config<S: WebhookSource>(
    webhooks: &WebhooksConfig,
    app: impl FnOnce() -> Result<Arc<AppConfig>, ConfigError>,
) -> Result<Webhook, WebhookConfigError> {
    let secrets = match webhooks
        .source(S::NAME)
        .map(|source| source.keys(S::SCHEME))
    {
        Some(Some(keys)) if !keys.is_empty() => keys,
        Some(None) => return Err(WebhookSecretError.into()),
        _ if S::SCHEME == WebhookScheme::Kxed => derived_secrets(app()?.as_ref(), S::NAME)?,
        _ => return Err(WebhookSecretError.into()),
    };
    Ok(Webhook::with_secrets(S::SCHEME, secrets))
}

fn derived_secrets(
    app: &AppConfig,
    name: &'static str,
) -> Result<Vec<Box<[u8]>>, WebhookConfigError> {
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
        return Err(WebhookConfigError::AppKeyMissing(name));
    }
    Ok(secrets)
}

fn mac(secret: &[u8], prefix: &str, body: &[u8]) -> [u8; 32] {
    let mut input = Vec::with_capacity(prefix.len() + body.len());
    input.extend_from_slice(prefix.as_bytes());
    input.extend_from_slice(body);
    hmac_sha256(secret, &input)
}

/// 只用签名覆盖的字节：未签名的头（例如 `X-GitHub-Delivery`）被改写时去重键不变。
fn digest(prefix: &str, body: &[u8]) -> String {
    let mut input = Vec::with_capacity(prefix.len() + body.len());
    input.extend_from_slice(prefix.as_bytes());
    input.extend_from_slice(body);
    sha256_hex(&input)
}

fn message_id() -> String {
    let mut bytes = [0; 16];
    fill_random_bytes(&mut bytes).expect("operating system random source");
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
