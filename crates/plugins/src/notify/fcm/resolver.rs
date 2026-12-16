use super::oauth::FcmTokenCache;
use super::{FcmConfig, FcmError};
use kxed_core::{AppCtx, ExposeSecret};
use ring::digest::{Context, SHA256};
use std::collections::HashMap;
use std::future::Future;
use std::pin::Pin;
use std::sync::{Arc, RwLock};

const MAX_CREDENTIAL_CACHE_ENTRIES: usize = 1_024;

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
    fingerprint: [u8; 32],
}

impl ResolvedFcmCredentials {
    pub(super) fn from_config(config: FcmConfig) -> Result<Self, FcmError> {
        let fingerprint = fingerprint_config(&config);
        let key_pair = config.parse_key_pair()?;
        let send_url = config.send_url();
        let tokens = FcmTokenCache::new(config.client_email, config.token_uri, key_pair);
        Ok(Self {
            project_id: config.project_id,
            send_url,
            tokens,
            fingerprint,
        })
    }
}

pub(super) struct FcmCredentialPool {
    default: Option<Arc<ResolvedFcmCredentials>>,
    resolver: Option<Arc<dyn FcmCredentialResolver>>,
    cache: RwLock<HashMap<String, Arc<ResolvedFcmCredentials>>>,
}

impl FcmCredentialPool {
    pub(super) fn from_static(credentials: ResolvedFcmCredentials) -> Self {
        Self {
            default: Some(Arc::new(credentials)),
            resolver: None,
            cache: RwLock::new(HashMap::new()),
        }
    }

    pub(super) fn from_resolver(resolver: Arc<dyn FcmCredentialResolver>) -> Self {
        Self {
            default: None,
            resolver: Some(resolver),
            cache: RwLock::new(HashMap::new()),
        }
    }

    pub(super) fn with_resolver(&self, resolver: Arc<dyn FcmCredentialResolver>) -> Self {
        Self {
            default: self.default.clone(),
            resolver: Some(resolver),
            cache: RwLock::new(HashMap::new()),
        }
    }

    pub(super) fn default_credentials(&self) -> Option<&Arc<ResolvedFcmCredentials>> {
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
    ) -> Result<Arc<ResolvedFcmCredentials>, FcmError> {
        let normalized = normalize_credential_key(credential_key)?;
        if normalized.is_none() {
            if let Some(default) = &self.default {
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
        let fingerprint = fingerprint_config(&config);
        let cache_key = normalized.unwrap_or_default();

        if let Ok(guard) = self.cache.read() {
            if let Some(existing) = guard.get(cache_key) {
                if existing.fingerprint == fingerprint {
                    return Ok(existing.clone());
                }
            }
        }

        let built = Arc::new(ResolvedFcmCredentials::from_config(config)?);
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

fn hash_str(hasher: &mut Context, value: &str) {
    hasher.update(&(value.len() as u64).to_le_bytes());
    hasher.update(value.as_bytes());
}
