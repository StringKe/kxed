//! 有状态令牌作用域诊断：解析 PAT / 会话的 `abilities` 集合，供 `AuthContext` 与业务层查询。
//!
//! 受限令牌的权限收窄统一由 `plugins::auth::engine` 内置全局 `forbid` 护栏执行，
//! 本模块不再持有任何授权裁决或 `GuardAccess` 包装逻辑。

use crate::auth::{AuthError, AuthGuards, AuthKind, AuthSessionInfo};
use kxed_core::Identity;

/// 认证身份在认证层解析出的有效令牌作用域。
#[derive(Clone, Debug, PartialEq, Eq)]
#[non_exhaustive]
pub enum TokenScope {
    /// 享有账户完整的角色与权限（Cookie 会话、JWT 及 `abilities` 含 `"*"` 的令牌）。
    Account,
    /// 受限令牌允许的精确动作 ID 列表。
    Abilities(Vec<String>),
    /// 认证记录不存在、已撤销、账户校验未通过或与身份属性不匹配。
    Revoked,
}

impl AuthGuards {
    /// 完整核验认证记录、账户状态与会话绑定后返回该身份的有效令牌作用域。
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

/// cookie session 不签发 abilities；其他 scheme 按记录判定。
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
