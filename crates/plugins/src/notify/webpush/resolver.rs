use super::super::credentials::{CredentialPool, hash_str};
use super::{WebPushConfig, WebPushError};
use kxed_core::{AppCtx, ExposeSecret};
use ring::digest::{Context, SHA256};
use ring::signature::EcdsaKeyPair;
use std::future::Future;
use std::pin::Pin;
use std::sync::Arc;
use std::time::Duration;

pub type WebPushCredentialFuture<'a> =
    Pin<Box<dyn Future<Output = Result<WebPushConfig, WebPushError>> + Send + 'a>>;

/// 按业务凭据键动态解析 Web Push VAPID 配置，支持多租户隔离与热轮换。
pub trait WebPushCredentialResolver: Send + Sync + 'static {
    fn resolve<'a>(
        &'a self,
        ctx: &'a AppCtx,
        credential_key: Option<&'a str>,
    ) -> WebPushCredentialFuture<'a>;
}

pub(super) struct ResolvedWebPushCredentials {
    pub(super) subject: String,
    pub(super) vapid_expiration: Duration,
    pub(super) default_ttl: u32,
    pub(super) allow_insecure_http: bool,
    pub(super) key_pair: EcdsaKeyPair,
    pub(super) public_key_b64: String,
}

impl ResolvedWebPushCredentials {
    pub(super) fn from_config(config: WebPushConfig) -> Result<Self, WebPushError> {
        let parsed = config.build_vapid_key()?;
        Ok(Self {
            subject: config.subject,
            vapid_expiration: config.vapid_expiration,
            default_ttl: config.default_ttl,
            allow_insecure_http: config.allow_insecure_http,
            key_pair: parsed.key_pair,
            public_key_b64: parsed.public_key_b64,
        })
    }
}

pub(super) type WebPushCredentialPool =
    CredentialPool<ResolvedWebPushCredentials, dyn WebPushCredentialResolver>;

impl WebPushCredentialPool {
    pub(super) async fn resolve(
        &self,
        ctx: &AppCtx,
        credential_key: Option<&str>,
    ) -> Result<Arc<ResolvedWebPushCredentials>, WebPushError> {
        let normalized = normalize_credential_key(credential_key)?;
        if normalized.is_none() {
            if let Some(default) = self.default_credentials() {
                return Ok(default.clone());
            }
        }
        let Some(resolver) = &self.resolver else {
            return Err(WebPushError::InvalidConfig(
                "web push message specified `credential_key`, but no credential resolver is configured"
                    .to_owned(),
            ));
        };

        let config = resolver.resolve(ctx, normalized).await?;
        self.cached(normalized, fingerprint_config(&config), || {
            ResolvedWebPushCredentials::from_config(config)
        })
    }
}

fn normalize_credential_key(key: Option<&str>) -> Result<Option<&str>, WebPushError> {
    let Some(raw) = key else {
        return Ok(None);
    };
    let trimmed = raw.trim();
    if trimmed.is_empty() {
        return Err(WebPushError::InvalidRequest(
            "web push `credential_key` must be non-empty when provided".to_owned(),
        ));
    }
    Ok(Some(trimmed))
}

fn fingerprint_config(config: &WebPushConfig) -> [u8; 32] {
    let mut hasher = Context::new(&SHA256);
    hash_str(&mut hasher, &config.subject);
    hash_str(&mut hasher, config.vapid_private_key.expose_secret());
    hasher.update(&config.vapid_expiration.as_nanos().to_le_bytes());
    hasher.update(&config.default_ttl.to_le_bytes());
    hasher.update(&[u8::from(config.allow_insecure_http)]);
    let digest = hasher.finish();
    let mut out = [0u8; 32];
    out.copy_from_slice(digest.as_ref());
    out
}
