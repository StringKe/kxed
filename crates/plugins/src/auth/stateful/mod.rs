mod config;
#[cfg(feature = "auth-session")]
mod cookie;
mod error;
mod events;
mod issuance;
mod login_options;
mod model;
mod prepare;
pub(crate) mod request_cache;
mod resolve;
mod revoke_hook;
pub mod store;
mod token;
mod unavailable;
mod validator;
mod verify_record;

pub use config::StatefulAuthConfig;
#[cfg(all(feature = "auth-session", test))]
pub(crate) use cookie::RETRY_LIMIT;
#[cfg(feature = "auth-session")]
pub(crate) use cookie::{CookiePeers, RetrySlots};
pub use error::AuthError;
pub use login_options::{LoginOptions, LoginPolicy};
pub use model::*;
pub use store::{AuthStore, MemoryAuthStore, SharedAuthStore};
#[cfg(any(feature = "auth-sql", all(feature = "auth", feature = "seaorm")))]
pub use store::{AuthTables, SqlAuthStore};
pub(crate) use token::token_guard;
pub use unavailable::UnavailableCause;
pub use validator::AuthSessionValidator;
pub(crate) use validator::{share, ErasedValidator, SharedValidator};

use kxed_core::audit::{current_actor, Actor, ActorIdKind};
use kxed_core::{GuardName, Identity};
use std::{sync::Arc, time::UNIX_EPOCH};

/// 单个守卫的有状态认证会话与令牌管理器：签发、核验、列举与撤销均严格隔离在本守卫命名空间及 Cookie 键内。
#[derive(Clone)]
pub struct AuthSessions {
    guard: GuardName,
    actor_id: ActorIdKind,
    store: SharedAuthStore,
    timeouts: Arc<store::timed::StoreTimeouts>,
    config: StatefulAuthConfig,
    validator: SharedValidator,
    connections: revoke_hook::RevokeHook,
    pub(crate) events: crate::auth::observer::AuthEvents,
    #[cfg(feature = "auth-session")]
    cookie: Option<cookie::CookieBinding>,
    /// 回原页排除的账户路由，含本 guard 的登录页；AuthPlugin 启动时按登记的登录页填入。
    #[cfg(feature = "auth-session")]
    pub(crate) account_routes: Arc<[String]>,
}

impl AuthSessions {
    /// 构造有状态认证会话管理器；必须提供 `validator` 以保证账户停用或删除时已签发记录立即失效。
    pub fn new(
        guard: GuardName,
        store: impl AuthStore,
        validator: impl AuthSessionValidator,
        config: StatefulAuthConfig,
        actor_id: ActorIdKind,
    ) -> Result<Self, AuthError> {
        let store = SharedAuthStore::new(store);
        Self::with_shared(guard, store, share(validator), config, actor_id)
    }

    pub(crate) fn with_shared(
        guard: GuardName,
        store: SharedAuthStore,
        validator: SharedValidator,
        config: StatefulAuthConfig,
        actor_id: ActorIdKind,
    ) -> Result<Self, AuthError> {
        config.validate().map_err(|_| AuthError::Invalid)?;
        let timeouts = Arc::new(store::timed::StoreTimeouts::default());
        let store = SharedAuthStore::new(store::timed::TimedAuthStore {
            inner: store,
            timeout: config.operation_timeout,
            timeouts: timeouts.clone(),
        });
        Ok(Self {
            guard,
            actor_id,
            store,
            timeouts,
            config,
            validator,
            connections: revoke_hook::RevokeHook::default(),
            events: Default::default(),
            #[cfg(feature = "auth-session")]
            cookie: None,
            #[cfg(feature = "auth-session")]
            account_routes: Arc::from(Vec::new()),
        })
    }

    /// 返回本管理器绑定的守卫名称。
    pub fn guard(&self) -> &GuardName {
        &self.guard
    }

    fn audit(&self, principal: Option<&AuthPrincipal>) -> Result<AuthAudit, AuthError> {
        let mut actor = current_actor();
        if let Some(principal) = principal.filter(|_| actor.is_system()) {
            actor = Actor::new(self.guard.as_str(), principal.subject.as_str())
                .map_err(|_| AuthError::Invalid)?;
        }
        Ok(AuthAudit {
            now: now()?,
            by: actor.stamp(self.actor_id).map_err(|_| AuthError::Invalid)?,
            retention_secs: self.config.revoked_retention.as_secs(),
        })
    }

    pub(crate) fn store_timeouts(&self) -> Arc<store::timed::StoreTimeouts> {
        self.timeouts.clone()
    }

    /// 底层存储是否仅驻留在当前进程内存内（独立运维命令进程据此拒绝读写空存储）。
    pub fn is_process_local(&self) -> bool {
        self.store.is_process_local()
    }

    /// 执行一次底层认证存储的健康检查。
    pub async fn health(&self) -> Result<(), AuthError> {
        self.store.health().await
    }

    /// 核验 `identity` 当前是否仍然有效（不推进闲置活动时间）。
    pub async fn is_identity_valid(&self, identity: &Identity) -> Result<bool, AuthError> {
        self.check_identity(identity, false).await
    }

    /// 核验 `identity` 当前是否有效并推进其最近活动时间。
    pub async fn record_activity(&self, identity: &Identity) -> Result<bool, AuthError> {
        self.check_identity(identity, true).await
    }

    /// 长连接服务端推送前的身份复查：每次实时读取存储且不推进活动时间，存储故障时返回 `None`。
    pub(crate) async fn revalidate_for_server(&self, identity: &Identity) -> Option<bool> {
        self.is_identity_valid(identity).await.ok()
    }

    async fn check_identity(&self, identity: &Identity, touch: bool) -> Result<bool, AuthError> {
        let Some(id) = identity.auth_session() else {
            return Ok(
                identity.expires_at().is_some() && !identity.is_expired_at(kxed_core::clock::now())
            );
        };
        if identity.guard() != &self.guard {
            return Ok(false);
        }
        let Some(record) = self.valid_record(id, touch).await? else {
            return Ok(false);
        };
        Ok(record.principal.subject == identity.subject()
            && record.principal.tenant.as_deref() == identity.tenant()
            && record.info.kind.scheme() == identity.scheme())
    }

    /// 校验 `identity` 绑定的有效记录是否显式包含 `ability`（或通配 `"*"`）。
    pub async fn allows(&self, identity: &Identity, ability: &str) -> Result<bool, AuthError> {
        let Some(id) = identity.auth_session() else {
            return Ok(false);
        };
        let Some(record) = self.valid_record(id, false).await? else {
            return Ok(false);
        };
        Ok(record.identity()? == *identity
            && record
                .info
                .abilities
                .iter()
                .any(|value| value == "*" || value == ability))
    }

    /// 按创建时间倒序列出 `subject` 当前仍活跃的全部会话与令牌摘要。
    pub async fn sessions(&self, subject: &str) -> Result<Vec<AuthSessionInfo>, AuthError> {
        let mut sessions = self
            .store
            .list(subject, now()?)
            .await?
            .into_iter()
            .map(|session| session.info)
            .collect::<Vec<_>>();
        sessions.sort_by(|a, b| {
            b.effective_created_at_ms()
                .cmp(&a.effective_created_at_ms())
                .then_with(|| a.id.cmp(&b.id))
        });
        Ok(sessions)
    }

    /// 按记录 ID 查询并校验单条活跃认证记录摘要。
    pub async fn session(&self, id: &str) -> Result<Option<AuthSessionInfo>, AuthError> {
        Ok(self
            .valid_record(id, false)
            .await?
            .map(|record| record.info))
    }

    /// 仅核对底层 `AuthStore` 与 validator（跳过服务端 `SessionReader` 回读），用于 `session.backend = "cookie"` 场景。
    #[cfg(feature = "livecell-fly")]
    pub(crate) async fn session_in_store(
        &self,
        id: &str,
    ) -> Result<Option<AuthSessionInfo>, AuthError> {
        self.session_in_store_with_touch(id, false).await
    }

    /// 核对底层 `AuthStore` 与 validator 并在有效时按节流间隔推进 `last_seen_at`，供 Spoke 活跃续期同步保活 Hub 会话。
    #[cfg(feature = "livecell-fly")]
    pub(crate) async fn session_in_store_touch(
        &self,
        id: &str,
    ) -> Result<Option<AuthSessionInfo>, AuthError> {
        self.session_in_store_with_touch(id, true).await
    }

    #[cfg(feature = "livecell-fly")]
    async fn session_in_store_with_touch(
        &self,
        id: &str,
        touch: bool,
    ) -> Result<Option<AuthSessionInfo>, AuthError> {
        if !touch {
            if let Some(info) = request_cache::get_store_info(&self.guard, id) {
                return Ok(Some(info));
            }
        }
        let Some(record) = self.load_record(id).await? else {
            return Ok(None);
        };
        if !self.is_owned_and_valid(&record).await? {
            return Ok(None);
        }
        let Some(record) = self.reread(record, touch).await? else {
            return Ok(None);
        };
        request_cache::record_store(&self.guard, &record);
        Ok(Some(record.info))
    }

    /// 清理至多 `limit` 条已过期或超过撤销保留期的认证记录。
    pub async fn prune(&self, limit: usize) -> Result<u64, AuthError> {
        if !(1..=kxed_core::command::MAX_RUN_ROWS).contains(&limit) {
            return Err(AuthError::Invalid);
        }
        self.store.prune(now()?, limit).await
    }

    /// 调用方已完成 `is_principal_valid` 校验，此处直接写入存储以避免单次签发重复查询账户状态。
    async fn persist(
        &self,
        record: StoredAuthSession,
        policy: LoginPolicy,
    ) -> Result<(), AuthError> {
        let audit = self.audit(Some(&record.principal))?;
        let limit = policy.effective_limit(self.config.max_sessions_per_subject);
        self.store.issue(record, policy, limit, &audit).await
    }
}

fn now() -> Result<i64, AuthError> {
    kxed_core::clock::now()
        .duration_since(UNIX_EPOCH)
        .ok()
        .and_then(|time| i64::try_from(time.as_secs()).ok())
        .ok_or_else(|| AuthError::unavailable(UnavailableCause::Clock))
}

fn now_ms() -> Result<i64, AuthError> {
    kxed_core::clock::now()
        .duration_since(UNIX_EPOCH)
        .ok()
        .and_then(|time| i64::try_from(time.as_millis()).ok())
        .ok_or_else(|| AuthError::unavailable(UnavailableCause::Clock))
}
