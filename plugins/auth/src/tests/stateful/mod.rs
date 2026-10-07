mod causes;
#[cfg(feature = "session")]
mod csrf;
#[cfg(feature = "session")]
mod guards;
mod lifecycle;
#[cfg(feature = "session")]
mod login;
#[cfg(feature = "session")]
mod outage;
mod plugin;
#[cfg(feature = "session")]
mod pools;
mod readiness;
mod reads;
#[cfg(feature = "session")]
mod rebind;
#[cfg(feature = "session")]
mod rebind_fixtures;
#[cfg(feature = "storage-sqlite")]
mod renew;
#[cfg(feature = "session")]
mod retirement;
#[cfg(feature = "session")]
mod session;
#[cfg(feature = "session")]
mod session_outage;
#[cfg(feature = "storage-sql")]
mod sql;
#[cfg(feature = "storage-sql")]
mod sql_audit;
#[cfg(feature = "storage-sqlite")]
mod sql_cause;
#[cfg(all(feature = "storage-sql", feature = "session"))]
mod sql_cookies;
#[cfg(feature = "storage-sqlite")]
mod sql_health;
#[cfg(feature = "storage-sql")]
mod sql_lifecycle;
#[cfg(feature = "storage-sql")]
mod sql_shared;
#[cfg(feature = "storage-sql")]
mod sql_writes;
mod store;
mod timeouts;
mod token;
mod topology;
#[cfg(feature = "session")]
mod withdrawal;

use crate::{
    AuthAudit, AuthError, AuthFuture, AuthSessionValidator, AuthSessions, AuthStore,
    StatefulAuthConfig, StoredAuthSession,
};
use kxed_core::audit::{Actor, ActorIdKind};
use kxed_core::testing::PluginHarness;
use kxed_core::GuardName;
use std::sync::atomic::{AtomicUsize, Ordering};
use std::sync::Arc;

/// 测试 subject 用 `alice` 这类文本，审计 id 取 varchar。
pub(super) const TEXT_IDS: ActorIdKind = ActorIdKind::Varchar(64);

pub(super) fn user() -> GuardName {
    GuardName::new("user").unwrap()
}

pub(super) fn sessions(store: Arc<dyn AuthStore>, config: StatefulAuthConfig) -> AuthSessions {
    validated(store, config, accepting())
}

pub(super) fn validated(
    store: Arc<dyn AuthStore>,
    config: StatefulAuthConfig,
    validator: Arc<dyn AuthSessionValidator>,
) -> AuthSessions {
    AuthSessions::new(user(), store, validator, config, TEXT_IDS).unwrap()
}

/// 账户状态不是被测对象时使用：每条记录的账户都有效。
pub(crate) fn accepting() -> Arc<dyn AuthSessionValidator> {
    Arc::new(Accepting)
}

struct Accepting;

impl AuthSessionValidator for Accepting {
    fn valid<'a>(&'a self, _: &'a StoredAuthSession) -> AuthFuture<'a, bool> {
        Box::pin(async { Ok(true) })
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
        retention_seconds: 0,
    }
}

#[derive(Default)]
struct AccountVersion(AtomicUsize);

impl AuthSessionValidator for AccountVersion {
    fn valid<'a>(&'a self, record: &'a StoredAuthSession) -> AuthFuture<'a, bool> {
        Box::pin(async move {
            let Some(stamp) = &record.principal.security_stamp else {
                return Err(AuthError::Unavailable);
            };
            Ok(*stamp == self.0.load(Ordering::SeqCst).to_string())
        })
    }
}
