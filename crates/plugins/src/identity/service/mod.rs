//! 四表统一身份核心服务 [`IdentityService`] 结构体定义与构造器。

mod apikey_pin_ops;
mod binding;
mod cache;
mod guest;
mod handle;
mod lifecycle;
mod login;
mod oauth_otp_ops;
mod passkey_ops;
mod rate_limit;
mod recovery_merge;
mod register;
mod security_ops;
mod session;
mod tickets;
mod totp_admin;
mod totp_ops;

pub use cache::SessionReadCache;
pub use handle::IdentityHandle;
pub use rate_limit::IdentityRateLimiter;

use crate::identity::compat::{BlindIndexRing, UtcTimestamp};
use crate::identity::config::{IdentityConfig, IdentityPolicy, RuntimePolicyOverrides};
use crate::identity::error::IdentityError;
use crate::identity::events::{IdentityEvent, IdentityEventBus};
use crate::identity::factors::{
    ApiKeyFactor, IdentityPasskeyStore, OAuthFactor, OtpFactor, PasskeyFactor, PasswordFactor,
    SharedOAuthVerifier, SharedPasskeyVerifier, TotpFactor,
};
use crate::identity::hooks::{NoopIdentityHooks, SharedIdentityHooks};
use crate::identity::metrics::IdentityMetrics;
use crate::identity::model::SessionTicket;
use crate::identity::public_id::{PublicIdGenerator, RandomDigitsGenerator};
use crate::identity::store::SharedIdentityStore;
use kxed_core::crypto::AppKeyRing;
use parking_lot::{Mutex, RwLock};
use std::collections::HashMap;
use std::sync::Arc;
use std::time::Duration;

pub(crate) const BLIND_INDEX_DOMAIN_ERASED: &str = "identity.erased.v1";
pub(crate) const CHALLENGE_TOKEN_PURPOSE: &str = "kxed.identity.challenge.v1";

/// 统一身份核心服务：编排四表存储、全认证因子、会话并发、3 档删除再注册、风控钩子与事件总线。
pub struct IdentityService {
    pub(crate) store: SharedIdentityStore,
    pub(crate) config: IdentityConfig,
    pub(crate) runtime_overrides: RwLock<RuntimePolicyOverrides>,
    pub(crate) blind_index: RwLock<BlindIndexRing>,
    pub(crate) keyring: AppKeyRing,
    pub(crate) public_id_gen: Arc<dyn PublicIdGenerator>,
    pub(crate) hooks: SharedIdentityHooks,
    pub(crate) events: IdentityEventBus,
    pub(crate) metrics: IdentityMetrics,
    pub(crate) rate_limiter: IdentityRateLimiter,
    pub(crate) session_cache: Option<SessionReadCache>,
    pub(crate) password: PasswordFactor,
    pub(crate) totp: TotpFactor,
    pub(crate) passkey: PasskeyFactor,
    pub(crate) passkey_verifier: Option<SharedPasskeyVerifier>,
    pub(crate) otp: OtpFactor,
    pub(crate) oauth: OAuthFactor,
    pub(crate) oauth_verifier: Option<SharedOAuthVerifier>,
    pub(crate) api_key: ApiKeyFactor,
    pub(crate) tickets: Mutex<HashMap<String, SessionTicket>>,
    pub(crate) recent_auth: Mutex<HashMap<i64, UtcTimestamp>>,
}

impl IdentityService {
    pub fn new(
        store: SharedIdentityStore,
        config: IdentityConfig,
        keyring: AppKeyRing,
    ) -> Result<Self, IdentityError> {
        config.policy.validate()?;
        let blind_index = BlindIndexRing::from_app_keyring(&keyring);
        let events = IdentityEventBus::new();
        let session_cache = config
            .session_read_cache_ttl_secs
            .filter(|secs| *secs > 0)
            .map(|secs| SessionReadCache::new(Duration::from_secs(secs)));
        if let Some(ref cache) = session_cache {
            let cache_clone = cache.clone();
            events.subscribe(move |evt| match evt {
                IdentityEvent::SessionRevoked {
                    session_id: Some(sid),
                    ..
                } => cache_clone.invalidate_session(*sid),
                IdentityEvent::SessionRevoked { user_id, .. }
                | IdentityEvent::UserStatusChanged { user_id, .. }
                | IdentityEvent::UserDeleted { user_id, .. }
                | IdentityEvent::UserErased { user_id, .. }
                | IdentityEvent::CredentialChanged { user_id, .. } => {
                    cache_clone.invalidate_user(*user_id);
                }
                IdentityEvent::RealmRevokedAll { realm_id, .. } => {
                    cache_clone.invalidate_realm(realm_id);
                }
                IdentityEvent::TenantStatusChanged { tenant_id, .. } => {
                    cache_clone.invalidate_tenant(tenant_id);
                }
                _ => {}
            });
        }
        let creds = &config.policy.credentials;
        Ok(Self {
            store,
            password: PasswordFactor::new(creds.password.clone(), creds.withdrawal_pin.clone()),
            totp: TotpFactor::new(creds.totp.clone(), keyring.clone()),
            passkey: PasskeyFactor::new(creds.passkey.clone()),
            passkey_verifier: None,
            otp: OtpFactor::new(creds.otp.clone()),
            oauth: OAuthFactor::new(creds.oauth.clone()),
            oauth_verifier: None,
            api_key: ApiKeyFactor::new(creds.api_key.clone()),
            config,
            runtime_overrides: RwLock::new(RuntimePolicyOverrides::default()),
            blind_index: RwLock::new(blind_index),
            keyring,
            public_id_gen: Arc::new(RandomDigitsGenerator::default()),
            hooks: Arc::new(NoopIdentityHooks),
            events,
            metrics: IdentityMetrics::new(),
            rate_limiter: IdentityRateLimiter::new(),
            session_cache,
            tickets: Mutex::new(HashMap::new()),
            recent_auth: Mutex::new(HashMap::new()),
        })
    }

    #[must_use]
    pub fn with_public_id_generator(mut self, generator: Arc<dyn PublicIdGenerator>) -> Self {
        self.public_id_gen = generator;
        self
    }

    #[must_use]
    pub fn with_hooks(mut self, hooks: SharedIdentityHooks) -> Self {
        self.hooks = hooks;
        self
    }

    /// 注册 OAuth 回调验证器。没有它，`complete_oauth_login` 一律拒绝，标准路由也不挂载 OAuth。
    #[must_use]
    pub fn with_oauth_verifier(mut self, verifier: SharedOAuthVerifier) -> Self {
        self.oauth_verifier = Some(verifier);
        self
    }

    /// 注册 Passkey 验证器。没有它，Passkey 的登记与登录一律拒绝，标准路由也不挂载 Passkey。
    #[must_use]
    pub fn with_passkey_verifier(mut self, verifier: SharedPasskeyVerifier) -> Self {
        self.passkey_verifier = Some(verifier);
        self
    }

    #[must_use]
    pub fn with_blind_index_ring(self, ring: BlindIndexRing) -> Self {
        *self.blind_index.write() = ring;
        self
    }

    #[cfg(feature = "auth-otp")]
    #[must_use]
    pub fn with_otp_service(mut self, otp_service: crate::auth::otp::OtpService) -> Self {
        self.otp = self.otp.with_otp_service(otp_service);
        self
    }

    /// 运行时热更新盲索引密钥环（用于无停机密钥轮换与回归测试）。
    pub fn set_blind_index_ring(&self, ring: BlindIndexRing) {
        *self.blind_index.write() = ring;
    }

    /// 运行时热覆盖策略（对接 `SettingsPlugin` / `Features` 实时生效、无需重启）。
    pub fn apply_runtime_overrides(&self, overrides: RuntimePolicyOverrides) {
        *self.runtime_overrides.write() = overrides;
        crate::auth::invalidate_turn_auth_caches();
    }

    pub fn runtime_overrides(&self) -> RuntimePolicyOverrides {
        self.runtime_overrides.read().clone()
    }

    pub fn store(&self) -> &SharedIdentityStore {
        &self.store
    }

    pub fn config(&self) -> &IdentityConfig {
        &self.config
    }

    pub fn policy(&self) -> &IdentityPolicy {
        &self.config.policy
    }

    pub fn events(&self) -> &IdentityEventBus {
        &self.events
    }

    pub fn metrics(&self) -> &IdentityMetrics {
        &self.metrics
    }

    pub fn oauth_factor(&self) -> &OAuthFactor {
        &self.oauth
    }

    pub fn passkey_store(&self) -> IdentityPasskeyStore {
        IdentityPasskeyStore::new(Arc::clone(&self.store))
    }
}
