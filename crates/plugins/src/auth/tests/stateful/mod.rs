mod accessors;
mod causes;
mod commands;
mod connection;
#[cfg(feature = "auth-session")]
mod csrf;
mod evict_oldest;
#[cfg(feature = "auth-session")]
mod guards;
mod lifecycle;
#[cfg(feature = "auth-session")]
mod login;
#[cfg(feature = "auth-session")]
mod outage;
mod plugin;
#[cfg(feature = "auth-session")]
mod pools;
mod readiness;
mod reads;
#[cfg(feature = "auth-session")]
mod rebind;
#[cfg(feature = "auth-session")]
mod rebind_fixtures;
#[cfg(feature = "auth-redis")]
mod redis;
#[cfg(feature = "auth-redis")]
mod redis_live;
#[cfg(feature = "auth-session")]
mod remember;
#[cfg(feature = "auth-sqlite")]
mod renew;
mod resolve;
#[cfg(feature = "auth-session")]
mod retirement;
#[cfg(feature = "auth-sqlite")]
mod schema;
#[cfg(feature = "auth-session")]
mod session;
#[cfg(feature = "auth-session")]
mod session_outage;
mod session_source;
#[cfg(any(feature = "auth-sql", all(feature = "auth", feature = "seaorm")))]
mod sql;
#[cfg(any(feature = "auth-sql", all(feature = "auth", feature = "seaorm")))]
mod sql_audit;
#[cfg(feature = "auth-sqlite")]
mod sql_cause;
#[cfg(all(
    any(feature = "auth-sql", all(feature = "auth", feature = "seaorm")),
    feature = "auth-session"
))]
mod sql_cookies;
#[cfg(feature = "auth-sqlite")]
mod sql_health;
#[cfg(any(feature = "auth-sql", all(feature = "auth", feature = "seaorm")))]
mod sql_lifecycle;
#[cfg(any(feature = "auth-postgres", feature = "auth-mysql"))]
mod sql_probe;
#[cfg(any(feature = "auth-sql", all(feature = "auth", feature = "seaorm")))]
mod sql_shared;
#[cfg(any(feature = "auth-sql", all(feature = "auth", feature = "seaorm")))]
mod sql_writes;
mod store;
mod timeouts;
mod token;
mod topology;
#[cfg(feature = "auth-session")]
mod withdrawal;

use crate::auth::{
    AuthAudit, AuthError, AuthSessionValidator, AuthSessions, AuthStore, StatefulAuthConfig,
    StoredAuthSession,
};
use kxed_core::GuardName;
use kxed_core::audit::{Actor, ActorIdKind};
use kxed_core::testing::PluginHarness;
use std::sync::atomic::{AtomicUsize, Ordering};

/// 测试 subject 用 `alice` 这类文本，审计 id 取 varchar。
pub(super) const TEXT_IDS: ActorIdKind = ActorIdKind::Varchar(64);

pub(super) fn user() -> GuardName {
    GuardName::new("user").unwrap()
}

pub(super) fn sessions(store: impl AuthStore, config: StatefulAuthConfig) -> AuthSessions {
    validated(store, config, accepting())
}

pub(super) fn validated(
    store: impl AuthStore,
    config: StatefulAuthConfig,
    validator: impl AuthSessionValidator,
) -> AuthSessions {
    AuthSessions::new(user(), store, validator, config, TEXT_IDS).unwrap()
}

/// 账户状态不是被测对象时使用：每条记录的账户都有效。
pub(crate) fn accepting() -> impl AuthSessionValidator {
    Accepting
}

struct Accepting;

impl AuthSessionValidator for Accepting {
    async fn is_valid(&self, _: &StoredAuthSession) -> Result<bool, AuthError> {
        Ok(true)
    }
}

/// 这里的路由同时承担登录入口，路径策略由 `tests::policy` 单独覆盖，此处按匿名默认。
pub(super) fn harness() -> PluginHarness {
    PluginHarness::new()
        .config_override("audit.actor_id_type", "varchar")
        .config_override("auth.default_policy", "anonymous")
}

pub(super) fn audit(now: i64) -> AuthAudit {
    AuthAudit {
        now,
        by: Actor::system().stamp(TEXT_IDS).unwrap(),
        retention_secs: 0,
    }
}

#[derive(Default)]
struct AccountVersion(AtomicUsize);

impl AuthSessionValidator for AccountVersion {
    async fn is_valid(&self, record: &StoredAuthSession) -> Result<bool, AuthError> {
        let Some(stamp) = &record.principal.security_stamp else {
            return Err(AuthError::Unavailable);
        };
        Ok(*stamp == self.0.load(Ordering::SeqCst).to_string())
    }
}
