use super::pkce::{now_unix_secs, validate_pending_state};
use super::{OAuthError, OAuthPendingState};
use crate::cache::{AppCtxCache, Cache, CacheError};
use kxed_core::auth::BoxFuture;
use kxed_core::{AppCtx, AppErr};
use serde::{Deserialize, Serialize};
use serde_json::Value;
use std::sync::Arc;
use std::time::Duration;

/// 默认 OAuth 授权暂存态在缓存中的键名前缀。
pub const DEFAULT_OAUTH_STATE_KEY_PREFIX: &str = "auth:oauth:state";
/// 已消费 `USED` 占位墓碑的默认最短保留时长，用于持续拦截过期前后的重放请求。
pub const DEFAULT_OAUTH_USED_TTL: Duration = Duration::from_secs(300);

const USED_SENTINEL: &[u8] = b"USED";
const MAX_STATE_KEY_LEN: usize = 512;
const MAX_STATE_CONTEXT_BYTES: usize = 16 * 1024;

/// 持久化在暂存态存储中的 OAuth 授权状态与可选业务上下文（如 `region_id`、`return_to`）。
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct OAuthStoredState {
    pub pending: OAuthPendingState,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub context: Option<Value>,
}

/// 跨重定向 OAuth 暂存态存储契约，要求消费操作具备单次原子防重放语义。
pub trait OAuthStateStore: Send + Sync + 'static {
    /// 按 `pending.expires_at` 计算 TTL 持久化授权暂存态及可选业务上下文。
    fn save(
        &self,
        pending: OAuthPendingState,
        context: Option<Value>,
    ) -> BoxFuture<'_, Result<(), OAuthError>>;

    /// 原子消费指定 `provider` 与 `state` 对应的暂存态；重放或并发竞争落败返回 [`OAuthError::StateReplayed`]。
    fn consume<'a>(
        &'a self,
        provider: &'a str,
        state: &'a str,
    ) -> BoxFuture<'a, Result<OAuthStoredState, OAuthError>>;

    /// 原子消费任意提供商的 `state`（用于单回调入口先反查 `pending.provider` 的场景）。
    fn consume_any<'a>(
        &'a self,
        state: &'a str,
    ) -> BoxFuture<'a, Result<OAuthStoredState, OAuthError>>;
}

impl<T: OAuthStateStore + ?Sized> OAuthStateStore for Arc<T> {
    fn save(
        &self,
        pending: OAuthPendingState,
        context: Option<Value>,
    ) -> BoxFuture<'_, Result<(), OAuthError>> {
        (**self).save(pending, context)
    }

    fn consume<'a>(
        &'a self,
        provider: &'a str,
        state: &'a str,
    ) -> BoxFuture<'a, Result<OAuthStoredState, OAuthError>> {
        (**self).consume(provider, state)
    }

    fn consume_any<'a>(
        &'a self,
        state: &'a str,
    ) -> BoxFuture<'a, Result<OAuthStoredState, OAuthError>> {
        (**self).consume_any(state)
    }
}

/// 基于 [`Cache`] 的 OAuth 暂存态存储：以 `insert_with_ttl` 写入并以原子 `compare_and_swap` 置 `USED` 占位防并发重放。
#[derive(Clone)]
pub struct CacheOAuthStateStore {
    cache: Arc<Cache>,
    key_prefix: String,
    used_tombstone_ttl: Duration,
}

impl CacheOAuthStateStore {
    /// 使用给定 [`Cache`] 句柄与默认前缀构造暂存态存储。
    pub fn new(cache: Arc<Cache>) -> Self {
        Self {
            cache,
            key_prefix: DEFAULT_OAUTH_STATE_KEY_PREFIX.to_owned(),
            used_tombstone_ttl: DEFAULT_OAUTH_USED_TTL,
        }
    }

    /// 从持有 [`CachePlugin`](crate::cache::CachePlugin) 的 [`AppCtx`] 便捷构造存储实例。
    #[track_caller]
    pub fn from_ctx(ctx: &AppCtx) -> Result<Self, AppErr> {
        Ok(Self::new(ctx.cache()?))
    }

    /// 自定义缓存键名前缀（非空）。
    pub fn with_key_prefix(mut self, prefix: impl Into<String>) -> Self {
        let prefix = prefix.into();
        if !prefix.trim().is_empty() {
            self.key_prefix = prefix.trim().to_owned();
        }
        self
    }

    /// 自定义已消费 `USED` 占位墓碑的最短保留时长。
    pub fn with_used_ttl(mut self, ttl: Duration) -> Self {
        if !ttl.is_zero() {
            self.used_tombstone_ttl = ttl;
        }
        self
    }

    /// 返回当前生效的缓存键前缀。
    pub fn key_prefix(&self) -> &str {
        &self.key_prefix
    }

    /// 按 `pending.expires_at` 剩余时长写入授权暂存态及可选业务上下文。
    pub async fn save(
        &self,
        pending: OAuthPendingState,
        context: Option<Value>,
    ) -> Result<(), OAuthError> {
        if pending.provider.trim().is_empty() {
            return Err(OAuthError::invalid_input(
                "pending.provider must not be empty",
            ));
        }
        validate_state_token(&pending.state, true)?;
        let now = now_unix_secs()?;
        if pending.is_expired(now) {
            return Err(OAuthError::StateExpired);
        }
        if let Some(ref value) = context {
            let encoded = serde_json::to_vec(value)
                .map_err(|_| OAuthError::invalid_input("OAuth state context must be valid JSON"))?;
            if encoded.len() > MAX_STATE_CONTEXT_BYTES {
                return Err(OAuthError::invalid_input(
                    "OAuth state context exceeds 16384 bytes",
                ));
            }
        }
        let ttl = remaining_ttl(pending.expires_at, now);
        let key = self.state_key(&pending.state);
        let record = OAuthStoredState { pending, context };
        let payload = serde_json::to_vec(&record).map_err(|error| {
            OAuthError::storage_unavailable(format!("serialize state: {error}"))
        })?;
        self.cache
            .insert_with_ttl(key, payload, ttl)
            .await
            .map_err(map_cache_error)
    }

    /// 校验 `provider` 与有效期后，以原子 `compare_and_swap` 将记录置为 `USED` 并返回暂存态。
    pub async fn consume(
        &self,
        provider: &str,
        state: &str,
    ) -> Result<OAuthStoredState, OAuthError> {
        if provider.trim().is_empty() {
            return Err(OAuthError::StateMismatch);
        }
        self.consume_inner(Some(provider), state).await
    }

    /// 不预设提供商名称，原子消费 `state` 并返回暂存态与业务上下文。
    pub async fn consume_any(&self, state: &str) -> Result<OAuthStoredState, OAuthError> {
        self.consume_inner(None, state).await
    }

    async fn consume_inner(
        &self,
        expected_provider: Option<&str>,
        state: &str,
    ) -> Result<OAuthStoredState, OAuthError> {
        validate_state_token(state, false)?;
        let key = self.state_key(state);
        let Some(bytes) = self.cache.get(&key).await.map_err(map_cache_error)? else {
            return Err(OAuthError::StateMismatch);
        };
        if bytes.as_ref() == USED_SENTINEL {
            return Err(OAuthError::StateReplayed);
        }
        let stored: OAuthStoredState = serde_json::from_slice(&bytes).map_err(|error| {
            OAuthError::storage_unavailable(format!("corrupted OAuth state record: {error}"))
        })?;
        let now = now_unix_secs()?;
        let provider = expected_provider.unwrap_or(stored.pending.provider.as_str());
        validate_pending_state(provider, state, &stored.pending, now)?;
        let used_ttl = remaining_ttl(stored.pending.expires_at, now).max(self.used_tombstone_ttl);
        let swapped = self
            .cache
            .compare_and_swap(key, Some(bytes.as_ref()), USED_SENTINEL, used_ttl)
            .await
            .map_err(map_cache_error)?;
        if !swapped {
            return Err(OAuthError::StateReplayed);
        }
        Ok(stored)
    }

    fn state_key(&self, state: &str) -> String {
        format!("{}:{state}", self.key_prefix)
    }
}

impl OAuthStateStore for CacheOAuthStateStore {
    fn save(
        &self,
        pending: OAuthPendingState,
        context: Option<Value>,
    ) -> BoxFuture<'_, Result<(), OAuthError>> {
        Box::pin(async move { CacheOAuthStateStore::save(self, pending, context).await })
    }

    fn consume<'a>(
        &'a self,
        provider: &'a str,
        state: &'a str,
    ) -> BoxFuture<'a, Result<OAuthStoredState, OAuthError>> {
        Box::pin(async move { CacheOAuthStateStore::consume(self, provider, state).await })
    }

    fn consume_any<'a>(
        &'a self,
        state: &'a str,
    ) -> BoxFuture<'a, Result<OAuthStoredState, OAuthError>> {
        Box::pin(async move { CacheOAuthStateStore::consume_any(self, state).await })
    }
}

fn validate_state_token(state: &str, as_input_error: bool) -> Result<(), OAuthError> {
    if state.is_empty()
        || state.len() > MAX_STATE_KEY_LEN
        || state
            .bytes()
            .any(|byte| byte.is_ascii_control() || byte.is_ascii_whitespace())
    {
        return Err(if as_input_error {
            OAuthError::invalid_input("OAuth state must be a non-empty URL-safe token")
        } else {
            OAuthError::StateMismatch
        });
    }
    Ok(())
}

fn remaining_ttl(expires_at: i64, now: i64) -> Duration {
    Duration::from_secs(expires_at.saturating_sub(now).max(1) as u64)
}

fn map_cache_error(error: CacheError) -> OAuthError {
    OAuthError::storage_unavailable(error.to_string())
}
