//! 有状态 token 的 abilities 是账户权限的上限：授权入口按它收窄 GuardAccess 给出的权限。

use crate::{AuthError, AuthGuards, AuthKind, AuthSessions};
use kxed_core::access::{permission_matches, AccessError, AccessFuture, Grants, GuardAccess};
use kxed_core::Identity;
use std::collections::BTreeSet;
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
    pub async fn token_scope(&self, identity: &Identity) -> Result<TokenScope, AuthError> {
        let Some(id) = scoped_session(identity) else {
            return Ok(TokenScope::Account);
        };
        match self.get(identity.guard().as_str()) {
            Some(sessions) => scope_of(sessions, identity, id).await,
            None => Ok(TokenScope::Revoked),
        }
    }
}

/// cookie session 不签发 abilities；其他 scheme（包括 Livecell 重建的身份）按记录判定。
fn scoped_session(identity: &Identity) -> Option<&str> {
    identity
        .auth_session()
        .filter(|_| identity.scheme() != AuthKind::Session.scheme())
}

async fn scope_of(
    sessions: &AuthSessions,
    identity: &Identity,
    id: &str,
) -> Result<TokenScope, AuthError> {
    let info = match sessions.session(id).await {
        Ok(info) => info,
        Err(AuthError::Invalid | AuthError::Unauthorized) => None,
        Err(error) => return Err(error),
    };
    let Some(info) = info else {
        return Ok(TokenScope::Revoked);
    };
    if info.guard != *identity.guard()
        || info.subject != identity.subject()
        || info.tenant.as_deref() != identity.tenant()
    {
        return Ok(TokenScope::Revoked);
    }
    Ok(match info.kind {
        AuthKind::Session => TokenScope::Account,
        AuthKind::Token if info.abilities.iter().any(|ability| ability == "*") => {
            TokenScope::Account
        }
        AuthKind::Token => TokenScope::Abilities(info.abilities),
    })
}

/// 注册到 `GuardAccessRegistry` 的包装：`AppCtx::require_role`/`require_permission` 与
/// AuthorizationPlugin 因此对受限 token 只看到交集权限、没有角色。
pub(crate) struct ScopedAccess {
    pub(crate) inner: Arc<dyn GuardAccess>,
    pub(crate) sessions: Arc<AuthSessions>,
}

impl GuardAccess for ScopedAccess {
    fn grants<'a>(&'a self, identity: &'a Identity) -> AccessFuture<'a> {
        Box::pin(async move {
            let scope = match scoped_session(identity) {
                None => TokenScope::Account,
                Some(id) => scope_of(&self.sessions, identity, id)
                    .await
                    .map_err(|_| AccessError::Unavailable)?,
            };
            match scope {
                TokenScope::Account => self.inner.grants(identity).await,
                TokenScope::Abilities(abilities) => {
                    let grants = self.inner.grants(identity).await?;
                    Ok(narrow(&grants, &abilities))
                }
                TokenScope::Revoked => Ok(Grants::default()),
            }
        })
    }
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
    Grants::new(std::iter::empty::<String>(), kept).unwrap_or_default()
}

fn valid_permission(ability: &str) -> bool {
    Grants::new(std::iter::empty::<String>(), [ability]).is_ok()
}
