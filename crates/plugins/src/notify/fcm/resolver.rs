use super::super::credentials::{CredentialPool, hash_str};
use super::oauth::FcmTokenCache;
use super::{FcmConfig, FcmError};
use kxed_core::{AppCtx, ExposeSecret};
use ring::digest::{Context, SHA256};
use std::future::Future;
use std::pin::Pin;
use std::sync::Arc;

pub type FcmCredentialFuture<'a> =
    Pin<Box<dyn Future<Output = Result<FcmConfig, FcmError>> + Send + 'a>>;

/// 按业务凭据键动态解析 FCM Service Account 配置，支持多项目隔离与密钥热轮换。
pub trait FcmCredentialResolver: Send + Sync + 'static {
    fn resolve<'a>(
        &'a self,
        ctx: &'a AppCtx,
        credential_key: Option<&'a str>,
    ) -> FcmCredentialFuture<'a>;
}

pub(super) struct ResolvedFcmCredentials {
    pub(super) project_id: String,
    pub(super) send_url: String,
    pub(super) tokens: FcmTokenCache,
}

impl ResolvedFcmCredentials {
    pub(super) fn from_config(config: FcmConfig) -> Result<Self, FcmError> {
        let key_pair = config.parse_key_pair()?;
        let send_url = config.send_url();
        let tokens = FcmTokenCache::new(config.client_email, config.token_uri, key_pair);
        Ok(Self {
            project_id: config.project_id,
            send_url,
            tokens,
        })
    }
}

pub(super) type FcmCredentialPool =
    CredentialPool<ResolvedFcmCredentials, dyn FcmCredentialResolver>;

impl FcmCredentialPool {
    pub(super) async fn resolve(
        &self,
        ctx: &AppCtx,
        credential_key: Option<&str>,
    ) -> Result<Arc<ResolvedFcmCredentials>, FcmError> {
        let normalized = normalize_credential_key(credential_key)?;
        if normalized.is_none() {
            if let Some(default) = self.default_credentials() {
                return Ok(default.clone());
            }
        }
        let Some(resolver) = &self.resolver else {
            return Err(FcmError::InvalidConfig(
                "fcm message specified `credential_key`, but no credential resolver is configured"
                    .to_owned(),
            ));
        };

        let config = resolver.resolve(ctx, normalized).await?;
        self.cached(normalized, fingerprint_config(&config), || {
            ResolvedFcmCredentials::from_config(config)
        })
    }
}

fn normalize_credential_key(key: Option<&str>) -> Result<Option<&str>, FcmError> {
    let Some(raw) = key else {
        return Ok(None);
    };
    let trimmed = raw.trim();
    if trimmed.is_empty() {
        return Err(FcmError::InvalidRequest(
            "fcm `credential_key` must be non-empty when provided".to_owned(),
        ));
    }
    Ok(Some(trimmed))
}

fn fingerprint_config(config: &FcmConfig) -> [u8; 32] {
    let mut hasher = Context::new(&SHA256);
    hash_str(&mut hasher, &config.project_id);
    hash_str(&mut hasher, &config.client_email);
    hash_str(&mut hasher, config.private_key_pem.expose_secret());
    hash_str(&mut hasher, &config.token_uri);
    hash_str(&mut hasher, &config.endpoint_base);
    let digest = hasher.finish();
    let mut out = [0u8; 32];
    out.copy_from_slice(digest.as_ref());
    out
}
