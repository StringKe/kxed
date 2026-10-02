mod config;
#[cfg(feature = "session")]
mod cookie;
mod issuance;
mod model;
pub mod store;
mod token;
mod unavailable;

pub use config::StatefulAuthConfig;
#[cfg(all(feature = "session", test))]
pub(crate) use cookie::RETRY_LIMIT;
#[cfg(feature = "session")]
pub(crate) use cookie::{CookiePeers, RetrySlots};
pub use model::*;
#[cfg(feature = "storage-sql")]
pub use store::SqlAuthStore;
pub use store::{AuthStore, MemoryAuthStore};
pub(crate) use token::token_guard;
pub use unavailable::UnavailableCause;

use kxed_core::audit::{current_actor, Actor, ActorIdKind};
use kxed_core::{GuardName, Identity};
use std::{
    sync::Arc,
    time::{SystemTime, UNIX_EPOCH},
};

/// 一个 guard 的认证记录管理：签发、验证、撤销都只作用于本 guard 的存储与 cookie key。
#[derive(Clone)]
pub struct AuthSessions {
    guard: GuardName,
    actor_id: ActorIdKind,
    store: Arc<dyn AuthStore>,
    timeouts: Arc<store::timed::StoreTimeouts>,
    config: StatefulAuthConfig,
    validator: Option<Arc<dyn AuthSessionValidator>>,
    #[cfg(feature = "session")]
    cookie: Option<cookie::CookieBinding>,
}

impl AuthSessions {
    pub fn new(
        guard: GuardName,
        store: Arc<dyn AuthStore>,
        config: StatefulAuthConfig,
        actor_id: ActorIdKind,
    ) -> Result<Self, AuthError> {
        config.validate().map_err(|_| AuthError::Invalid)?;
        let timeouts = Arc::new(store::timed::StoreTimeouts::default());
        let store = Arc::new(store::timed::TimedAuthStore {
            inner: store,
            timeout: std::time::Duration::from_secs(config.operation_timeout_seconds),
            timeouts: timeouts.clone(),
        });
        Ok(Self {
            guard,
            actor_id,
            store,
            timeouts,
            config,
            validator: None,
            #[cfg(feature = "session")]
            cookie: None,
        })
    }

    pub fn guard(&self) -> &GuardName {
        &self.guard
    }

    pub fn with_validator(mut self, validator: Arc<dyn AuthSessionValidator>) -> Self {
        self.validator = Some(validator);
        self
    }

    /// 没有登录用户时，签发由被签发的 principal 自己完成；其余写入记录当前操作者。
    fn audit(&self, principal: Option<&AuthPrincipal>) -> Result<AuthAudit, AuthError> {
        let mut actor = current_actor();
        if let Some(principal) = principal.filter(|_| actor.is_system()) {
            actor = Actor::new(self.guard.as_str(), principal.subject.as_str())
                .map_err(|_| AuthError::Invalid)?;
        }
        Ok(AuthAudit {
            now: now()?,
            by: actor.stamp(self.actor_id).map_err(|_| AuthError::Invalid)?,
            retention_seconds: self.config.revoked_retention_seconds,
        })
    }

    pub fn has_validator(&self) -> bool {
        self.validator.is_some()
    }

    pub(crate) fn store_timeouts(&self) -> Arc<store::timed::StoreTimeouts> {
        self.timeouts.clone()
    }

    pub async fn health(&self) -> Result<(), AuthError> {
        self.store.health().await
    }

    pub async fn validate_identity(&self, identity: &Identity) -> Result<bool, AuthError> {
        self.check_identity(identity, false).await
    }

    pub async fn record_activity(&self, identity: &Identity) -> Result<bool, AuthError> {
        self.check_identity(identity, true).await
    }

    async fn check_identity(&self, identity: &Identity, touch: bool) -> Result<bool, AuthError> {
        let Some(id) = identity.auth_session() else {
            return Ok(
                identity.expires_at().is_some() && !identity.is_expired_at(SystemTime::now())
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

    pub async fn sessions(&self, subject: &str) -> Result<Vec<AuthSessionInfo>, AuthError> {
        let mut sessions = self
            .store
            .list(subject, now()?)
            .await?
            .into_iter()
            .map(|session| session.info)
            .collect::<Vec<_>>();
        sessions.sort_by(|a, b| {
            b.created_at
                .cmp(&a.created_at)
                .then_with(|| a.id.cmp(&b.id))
        });
        Ok(sessions)
    }

    pub async fn session(&self, id: &str) -> Result<Option<AuthSessionInfo>, AuthError> {
        Ok(self
            .valid_record(id, false)
            .await?
            .map(|record| record.info))
    }

    pub async fn revoke(&self, subject: &str, scope: RevokeScope) -> Result<u64, AuthError> {
        let audit = self.audit(None)?;
        self.store.revoke(subject, scope, &audit).await
    }

    pub async fn revoke_current(&self, identity: &Identity) -> Result<bool, AuthError> {
        let id = identity.auth_session().ok_or(AuthError::Invalid)?;
        if identity.guard() != &self.guard {
            return Err(AuthError::Invalid);
        }
        Ok(self
            .revoke(identity.subject(), RevokeScope::Session(id.to_owned()))
            .await?
            != 0)
    }

    pub async fn prune(&self, limit: usize) -> Result<u64, AuthError> {
        if !(1..=10_000).contains(&limit) {
            return Err(AuthError::Invalid);
        }
        self.store.prune(now()?, limit).await
    }

    async fn valid_record(
        &self,
        id: &str,
        touch: bool,
    ) -> Result<Option<StoredAuthSession>, AuthError> {
        let Some(record) = self.load_record(id).await? else {
            return Ok(None);
        };
        self.validate_record(record, touch).await
    }

    async fn load_record(&self, id: &str) -> Result<Option<StoredAuthSession>, AuthError> {
        if !token::valid_id(id) {
            return Ok(None);
        }
        self.store.load(id, now()?, false).await
    }

    async fn validate_record(
        &self,
        record: StoredAuthSession,
        touch: bool,
    ) -> Result<Option<StoredAuthSession>, AuthError> {
        if !self.owned_and_valid(&record).await? {
            return Ok(None);
        }
        if record.info.kind == AuthKind::Session {
            #[cfg(feature = "session")]
            if !self.cookie_valid(&record).await? {
                return Ok(None);
            }
            #[cfg(not(feature = "session"))]
            return Ok(None);
        }
        self.reread(record, touch).await
    }

    async fn owned_and_valid(&self, record: &StoredAuthSession) -> Result<bool, AuthError> {
        // 两个 guard 误用同一存储 namespace 时，拒绝把另一套用户体系的记录当成本 guard 的身份。
        if record.info.guard != self.guard {
            return Err(AuthError::unavailable_by(
                UnavailableCause::ForeignGuard,
                &self.guard,
            ));
        }
        self.principal_valid(record).await
    }

    async fn reread(
        &self,
        record: StoredAuthSession,
        touch: bool,
    ) -> Result<Option<StoredAuthSession>, AuthError> {
        // 没有验证器也不是 cookie 记录时首次读取之后没有 await，重读得不到新结论；本秒已续期的记录也无需再写。
        if self.validator.is_none()
            && record.info.kind != AuthKind::Session
            && (!touch || record.info.last_seen_at >= now()?)
        {
            return Ok(Some(record));
        }
        // 验证器可能执行远程调用，结束后再次读取，不能让已撤销记录被活动续期复活。
        self.store.load(&record.info.id, now()?, touch).await
    }

    async fn principal_valid(&self, record: &StoredAuthSession) -> Result<bool, AuthError> {
        match &self.validator {
            Some(validator) => tokio::time::timeout(
                std::time::Duration::from_secs(self.config.operation_timeout_seconds),
                validator.valid(record),
            )
            .await
            .map_err(|_| {
                AuthError::unavailable_by(UnavailableCause::ValidatorTimeout, &self.guard)
            })?,
            None if record.principal.security_stamp.is_some() => Err(AuthError::unavailable_by(
                UnavailableCause::ValidatorMissing,
                &self.guard,
            )),
            None => Ok(true),
        }
    }

    fn prepare(
        &self,
        principal: AuthPrincipal,
        kind: AuthKind,
        options: &LoginOptions,
    ) -> Result<StoredAuthSession, AuthError> {
        principal.validate(&self.guard, self.actor_id)?;
        let max_lifetime = match kind {
            AuthKind::Token => self.config.token_lifetime_seconds,
            AuthKind::Session => self.config.session_lifetime_seconds,
        };
        let lifetime = options.lifetime_seconds.unwrap_or(max_lifetime);
        let idle = options.idle_seconds.unwrap_or(match kind {
            AuthKind::Token => 0,
            AuthKind::Session => self.config.session_idle_seconds.min(lifetime),
        });
        let mut abilities = std::collections::HashSet::new();
        if lifetime == 0
            || lifetime > max_lifetime
            || idle > lifetime
            || options.device.len() > 128
            || options.device.bytes().any(|byte| byte.is_ascii_control())
            || options.abilities.len() > 64
            || options.abilities.iter().any(|ability| {
                ability.is_empty()
                    || ability.len() > 128
                    || ability
                        .bytes()
                        .any(|byte| byte.is_ascii_whitespace() || byte.is_ascii_control())
                    || !abilities.insert(ability)
            })
        {
            return Err(AuthError::Invalid);
        }
        let now = now()?;
        Ok(StoredAuthSession {
            info: AuthSessionInfo {
                id: token::random_id()?,
                guard: self.guard.clone(),
                subject: principal.subject.clone(),
                tenant: principal.tenant.clone(),
                kind,
                device: options.device.clone(),
                abilities: options.abilities.clone(),
                created_at: now,
                expires_at: now + lifetime as i64,
                last_seen_at: now,
                idle_seconds: idle,
            },
            principal,
            token_hash: None,
            cookie_id: None,
        })
    }

    /// 调用方已用 `principal_valid` 校验过 record；这里不再调用验证器，避免一次签发触发两次账户查询。
    async fn persist(
        &self,
        record: StoredAuthSession,
        policy: LoginPolicy,
    ) -> Result<(), AuthError> {
        let audit = self.audit(Some(&record.principal))?;
        self.store
            .issue(record, policy, self.config.max_sessions_per_subject, &audit)
            .await
    }
}

fn now() -> Result<i64, AuthError> {
    SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .ok()
        .and_then(|time| i64::try_from(time.as_secs()).ok())
        .ok_or_else(|| AuthError::unavailable(UnavailableCause::Clock))
}
