use super::{WebPushConfig, WebPushError};
use kxed_core::{AppCtx, ExposeSecret};
use ring::digest::{Context, SHA256};
use ring::signature::EcdsaKeyPair;
use std::collections::HashMap;
use std::future::Future;
use std::pin::Pin;
use std::sync::{Arc, RwLock};
use std::time::Duration;

const MAX_CREDENTIAL_CACHE_ENTRIES: usize = 1_024;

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
    fingerprint: [u8; 32],
}

impl ResolvedWebPushCredentials {
    pub(super) fn from_config(config: WebPushConfig) -> Result<Self, WebPushError> {
        let fingerprint = fingerprint_config(&config);
        let parsed = config.build_vapid_key()?;
        Ok(Self {
            subject: config.subject,
            vapid_expiration: config.vapid_expiration,
            default_ttl: config.default_ttl,
            allow_insecure_http: config.allow_insecure_http,
            key_pair: parsed.key_pair,
            public_key_b64: parsed.public_key_b64,
            fingerprint,
        })
    }
}

pub(super) struct WebPushCredentialPool {
    default: Option<Arc<ResolvedWebPushCredentials>>,
    resolver: Option<Arc<dyn WebPushCredentialResolver>>,
    cache: RwLock<HashMap<String, Arc<ResolvedWebPushCredentials>>>,
}

impl WebPushCredentialPool {
    pub(super) fn from_static(credentials: ResolvedWebPushCredentials) -> Self {
        Self {
            default: Some(Arc::new(credentials)),
            resolver: None,
            cache: RwLock::new(HashMap::new()),
        }
    }

    pub(super) fn from_resolver(resolver: Arc<dyn WebPushCredentialResolver>) -> Self {
        Self {
            default: None,
            resolver: Some(resolver),
            cache: RwLock::new(HashMap::new()),
        }
    }

    pub(super) fn with_resolver(
        &self,
        resolver: Arc<dyn WebPushCredentialResolver>,
    ) -> Self {
        Self {
            default: self.default.clone(),
            resolver: Some(resolver),
            cache: RwLock::new(HashMap::new()),
        }
    }

    pub(super) fn default_credentials(&self) -> Option<&Arc<ResolvedWebPushCredentials>> {
        self.default.as_ref()
    }

    pub(super) fn has_resolver(&self) -> bool {
        self.resolver.is_some()
    }

    pub(super) fn invalidate(&self, credential_key: &str) {
        if let Ok(mut guard) = self.cache.write() {
            guard.remove(credential_key);
        }
    }

    pub(super) fn clear_cache(&self) {
        if let Ok(mut guard) = self.cache.write() {
            guard.clear();
        }
    }

    pub(super) async fn resolve(
        &self,
        ctx: &AppCtx,
        credential_key: Option<&str>,
    ) -> Result<Arc<ResolvedWebPushCredentials>, WebPushError> {
        let normalized = normalize_credential_key(credential_key)?;
        if normalized.is_none() {
            if let Some(default) = &self.default {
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
        let fingerprint = fingerprint_config(&config);
        let cache_key = normalized.unwrap_or_default();

        if let Ok(guard) = self.cache.read() {
            if let Some(existing) = guard.get(cache_key) {
                if existing.fingerprint == fingerprint {
                    return Ok(existing.clone());
                }
            }
        }

        let built = Arc::new(ResolvedWebPushCredentials::from_config(config)?);
        if let Ok(mut guard) = self.cache.write() {
            if let Some(existing) = guard.get(cache_key) {
                if existing.fingerprint == fingerprint {
                    return Ok(existing.clone());
                }
            }
            if guard.len() >= MAX_CREDENTIAL_CACHE_ENTRIES && !guard.contains_key(cache_key) {
                guard.clear();
            }
            guard.insert(cache_key.to_owned(), built.clone());
        }
        Ok(built)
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

fn hash_str(hasher: &mut Context, value: &str) {
    hasher.update(&(value.len() as u64).to_le_bytes());
    hasher.update(value.as_bytes());
}
