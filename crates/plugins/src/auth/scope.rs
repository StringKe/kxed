//! 有状态 token 的 abilities 是账户权限的上限：授权入口按它收窄 GuardAccess 给出的权限。

use crate::auth::{AuthConfig, AuthError, AuthGuards, AuthKind, AuthSessionInfo, AuthSessions};
use kxed_core::access::{
    matches_permission, AccessError, Grants, GuardAccess, GuardAccessRegistry, SharedGuardAccess,
};
use kxed_core::{GuardName, Identity};
use std::collections::{BTreeMap, BTreeSet};
use std::sync::Arc;

/// 认证身份在授权裁决时的有效权限范围。
#[derive(Clone, Debug, PartialEq, Eq)]
#[non_exhaustive]
pub enum TokenScope {
    /// 享有账户完整的角色与权限（Cookie 会话、JWT 及 `abilities` 含 `"*"` 的令牌）。
    Account,
    /// 仅限与所列 `abilities` 交集内的权限，不赋予任何角色。
    Abilities(Vec<String>),
    /// 认证记录不存在、已撤销、账户校验未通过或与身份属性不匹配。
    Revoked,
}

impl AuthGuards {
    /// 完整核验认证记录、账户状态与会话绑定后返回该身份的有效权限范围。
    pub async fn token_scope(&self, identity: &Identity) -> Result<TokenScope, AuthError> {
        let Some(id) = scoped_session(identity) else {
            return Ok(snapshot_scope(identity));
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

/// Task 与跨进程执行里的身份没有认证记录，受限 token 按提交时快照的 abilities 收窄。
fn snapshot_scope(identity: &Identity) -> TokenScope {
    match identity.abilities() {
        Some(abilities) => {
            TokenScope::Abilities(abilities.iter().map(ToString::to_string).collect())
        }
        None => TokenScope::Account,
    }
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

/// 包装 `GuardAccess` 以对受限令牌取交集权限并剥离角色。
pub(crate) struct ScopedAccess {
    inner: SharedGuardAccess,
    sessions: Arc<AuthSessions>,
}

impl ScopedAccess {
    pub(crate) fn new(inner: SharedGuardAccess, sessions: Arc<AuthSessions>) -> Self {
        Self { inner, sessions }
    }
}

impl ScopedAccess {
    async fn narrowed(
        &self,
        identity: &Identity,
        scope: TokenScope,
    ) -> Result<Grants, AccessError> {
        match scope {
            TokenScope::Account => self.inner.grants(identity).await,
            TokenScope::Abilities(abilities) => {
                Ok(narrow(&self.inner.grants(identity).await?, &abilities))
            }
            TokenScope::Revoked => Ok(Grants::default()),
        }
    }
}

impl GuardAccess for ScopedAccess {
    async fn grants(&self, identity: &Identity) -> Result<Grants, AccessError> {
        let scope = match scoped_session(identity) {
            None => snapshot_scope(identity),
            Some(id) => {
                // 经 `AppCtx` 调用时 HTTP 准入或连接上的 `require_identity` 已校验身份，这里只取 kind 与 abilities。
                let record = self.sessions.load_record(id).await;
                let info =
                    absent_on_rejection(record.map(|record| record.map(|record| record.info)))
                        .map_err(|_| AccessError::Unavailable)?;
                scope_of(info, identity)
            }
        };
        self.narrowed(identity, scope).await
    }

    /// 身份刚由 `record_activity` 完成记录读取、账户校验与重读，直接复用身份携带的 `abilities` 快照，无需为读取 `abilities` 再次查询记录。
    async fn verified_grants(&self, identity: &Identity) -> Result<Grants, AccessError> {
        self.narrowed(identity, snapshot_scope(identity)).await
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
        let timeout = config.stateful_of(&name).operation_timeout;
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
            if grant == ability.as_str() || matches_permission(ability, grant) {
                kept.insert(grant.to_string());
            } else if matches_permission(grant, ability) {
                kept.insert(ability.clone());
            }
        }
    }
    Grants::permissions_only(kept).unwrap_or_default()
}

fn valid_permission(ability: &str) -> bool {
    Grants::permissions_only([ability]).is_ok()
}
