//! 有状态 token 的 abilities 是账户权限的上限：授权入口按它收窄 GuardAccess 给出的权限。

use crate::{AuthConfig, AuthError, AuthGuards, AuthKind, AuthSessionInfo, AuthSessions};
use kxed_core::access::{
    permission_matches, AccessError, Grants, GuardAccess, GuardAccessRegistry, SharedGuardAccess,
};
use kxed_core::{GuardName, Identity};
use std::collections::{BTreeMap, BTreeSet};
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::Arc;

/// 一个身份在授权时的有效范围。session、JWT 与 `abilities` 含 `*` 的 token 是 `Account`；
/// 其余 token 只在 `Abilities` 覆盖的权限内生效；找不到记录或记录与身份不符是 `Revoked`。
#[derive(Clone, Debug, PartialEq, Eq)]
#[non_exhaustive]
pub enum TokenScope {
    Account,
    Abilities(Vec<String>),
    Revoked,
}

impl AuthGuards {
    /// 完整校验认证记录与账户（validator 与 cookie 绑定）后给出范围，调用方不必先复查身份。
    pub async fn token_scope(&self, identity: &Identity) -> Result<TokenScope, AuthError> {
        let Some(id) = scoped_session(identity) else {
            return Ok(TokenScope::Account);
        };
        let Some(sessions) = self.get(identity.guard().as_str()) else {
            return Ok(TokenScope::Revoked);
        };
        let info = absent_on_rejection(sessions.session(id).await)?;
        Ok(scope_of(info, identity))
    }
}

/// cookie session 不签发 abilities；其他 scheme（包括 Livecell 重建的身份）按记录判定。
fn scoped_session(identity: &Identity) -> Option<&str> {
    identity
        .auth_session()
        .filter(|_| identity.scheme() != AuthKind::Session.scheme())
}

fn absent_on_rejection(
    loaded: Result<Option<AuthSessionInfo>, AuthError>,
) -> Result<Option<AuthSessionInfo>, AuthError> {
    match loaded {
        Err(AuthError::Invalid | AuthError::Unauthorized) => Ok(None),
        other => other,
    }
}

fn scope_of(info: Option<AuthSessionInfo>, identity: &Identity) -> TokenScope {
    let Some(info) = info else {
        return TokenScope::Revoked;
    };
    if info.guard != *identity.guard()
        || info.subject != identity.subject()
        || info.tenant.as_deref() != identity.tenant()
    {
        return TokenScope::Revoked;
    }
    match info.kind {
        AuthKind::Session => TokenScope::Account,
        AuthKind::Token if info.abilities.iter().any(|ability| ability == "*") => {
            TokenScope::Account
        }
        AuthKind::Token => TokenScope::Abilities(info.abilities),
    }
}

/// 注册到 `GuardAccessRegistry` 的包装：`AppCtx::require_role`/`require_permission` 与
/// AuthorizationPlugin 因此对受限 token 只看到交集权限、没有角色。
pub(crate) struct ScopedAccess {
    inner: SharedGuardAccess,
    sessions: Arc<AuthSessions>,
    empty_abilities_logged: AtomicBool,
}

impl ScopedAccess {
    pub(crate) fn new(inner: SharedGuardAccess, sessions: Arc<AuthSessions>) -> Self {
        Self {
            inner,
            sessions,
            empty_abilities_logged: AtomicBool::new(false),
        }
    }

    /// 缺省的 `LoginOptions` 签出没有 abilities 的 token：账户的角色与权限全被收掉，403 本身不说原因。
    /// 与缺 `GuardAccess` 来源的那条一样，每个 guard 只写一条 warn。
    fn log_empty_abilities(&self, identity: &Identity, grants: &Grants) {
        let account_has_grants = *grants != Grants::default();
        if !account_has_grants || self.empty_abilities_logged.swap(true, Ordering::Relaxed) {
            return;
        }
        tracing::warn!(
            guard = %identity.guard(),
            "token has no abilities, so none of the account's roles and permissions apply and every require_role or require_permission is denied; issue it with LoginOptions {{ abilities: vec![\"*\".to_owned()], .. }} to carry the whole account, or list the permissions it may use"
        );
    }
}

impl GuardAccess for ScopedAccess {
    async fn grants(&self, identity: &Identity) -> Result<Grants, AccessError> {
        let scope = match scoped_session(identity) {
            None => TokenScope::Account,
            Some(id) => {
                // 经 `AppCtx` 调用时 HTTP 准入或连接上的 `require_identity` 已校验身份，这里只取 kind 与 abilities。
                let record = self.sessions.load_record(id).await;
                let info =
                    absent_on_rejection(record.map(|record| record.map(|record| record.info)))
                        .map_err(|_| AccessError::Unavailable)?;
                scope_of(info, identity)
            }
        };
        match scope {
            TokenScope::Account => self.inner.grants(identity).await,
            TokenScope::Abilities(abilities) => {
                let grants = self.inner.grants(identity).await?;
                if abilities.is_empty() {
                    self.log_empty_abilities(identity, &grants);
                }
                Ok(narrow(&grants, &abilities))
            }
            TokenScope::Revoked => Ok(Grants::default()),
        }
    }
}

/// 有认证记录的 guard 的来源包一层 `ScopedAccess`，只接受 JWT 的 guard 原样登记。
pub(crate) fn access_registry(
    sources: Vec<(GuardName, SharedGuardAccess)>,
    guards: &BTreeMap<GuardName, Arc<AuthSessions>>,
    config: &AuthConfig,
) -> GuardAccessRegistry {
    let mut access = GuardAccessRegistry::new();
    for (name, inner) in sources {
        let timeout = config.stateful_for(name.as_str()).operation_timeout;
        let source = match guards.get(&name) {
            Some(sessions) => SharedGuardAccess::new(ScopedAccess::new(inner, sessions.clone())),
            None => inner,
        };
        access.register(name, source, timeout);
    }
    access
}

/// 权限模式的交集：两侧各取被对方覆盖的那一个，保留更窄的模式。
pub(crate) fn narrow(grants: &Grants, abilities: &[String]) -> Grants {
    let mut kept = BTreeSet::new();
    for grant in grants.permissions() {
        for ability in abilities.iter().filter(|ability| valid_permission(ability)) {
            if grant == ability.as_str() || permission_matches(ability, grant) {
                kept.insert(grant.to_string());
            } else if permission_matches(grant, ability) {
                kept.insert(ability.clone());
            }
        }
    }
    Grants::permissions_only(kept).unwrap_or_default()
}

fn valid_permission(ability: &str) -> bool {
    Grants::permissions_only([ability]).is_ok()
}
