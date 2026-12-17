//! Personal Access Token（Sanctum 风格）守卫辅助：提供零样板校验器与面向上层业务的令牌生命周期句柄。

use crate::auth::{
    AuthError, AuthKind, AuthPrincipal, AuthSessionInfo, AuthSessionValidator, AuthSessions,
    IssuedToken, LoginOptions, LoginPolicy, RevokeScope, StoredAuthSession,
};
use kxed_core::GuardName;
use std::sync::Arc;
use std::time::Duration;

/// 始终放行的账户校验器：适用于不绑定数据库账户表的独立 PAT / 服务账号 guard。
#[derive(Clone, Copy, Debug, Default)]
pub struct AlwaysValidSession;

impl AuthSessionValidator for AlwaysValidSession {
    async fn is_valid(&self, _session: &StoredAuthSession) -> Result<bool, AuthError> {
        Ok(true)
    }
}

/// 面向 Personal Access Token 的高层管理句柄，底层复用 [`AuthSessions`] 与 `kxt2_<guard>_` 令牌体系。
#[derive(Clone)]
pub struct PersonalAccessTokens {
    sessions: Arc<AuthSessions>,
}

impl PersonalAccessTokens {
    pub(crate) fn new(sessions: Arc<AuthSessions>) -> Self {
        Self { sessions }
    }

    /// 返回当前 PAT 句柄绑定的守卫名称。
    pub fn guard(&self) -> &GuardName {
        self.sessions.guard()
    }

    /// 签发一条具名 Personal Access Token；`name` 不可为空，权限严格受 `abilities` 集合约束。
    pub async fn issue<I, S>(
        &self,
        subject: impl Into<String>,
        name: impl Into<String>,
        abilities: I,
        ttl: Option<Duration>,
    ) -> Result<IssuedToken, AuthError>
    where
        I: IntoIterator<Item = S>,
        S: Into<String>,
    {
        let name = name.into();
        if name.trim().is_empty() {
            return Err(AuthError::Invalid);
        }
        let abilities: Vec<String> = abilities.into_iter().map(Into::into).collect();
        let lifetime_secs = match ttl {
            Some(duration) if duration.is_zero() => return Err(AuthError::Invalid),
            Some(duration) => Some(duration.as_secs().max(1)),
            None => None,
        };
        let options = LoginOptions {
            device: name,
            abilities,
            lifetime_secs,
            idle_secs: None,
            policy: LoginPolicy::Concurrent,
            remember: false,
            ip: None,
            user_agent: None,
            amr: Vec::new(),
        };
        self.sessions
            .issue_token(AuthPrincipal::new(subject), options)
            .await
    }

    /// 签发绑定租户的 Personal Access Token。
    pub async fn issue_for_tenant<I, S>(
        &self,
        subject: impl Into<String>,
        tenant: impl Into<String>,
        name: impl Into<String>,
        abilities: I,
        ttl: Option<Duration>,
    ) -> Result<IssuedToken, AuthError>
    where
        I: IntoIterator<Item = S>,
        S: Into<String>,
    {
        let name = name.into();
        if name.trim().is_empty() {
            return Err(AuthError::Invalid);
        }
        let abilities: Vec<String> = abilities.into_iter().map(Into::into).collect();
        let lifetime_secs = match ttl {
            Some(duration) if duration.is_zero() => return Err(AuthError::Invalid),
            Some(duration) => Some(duration.as_secs().max(1)),
            None => None,
        };
        let options = LoginOptions {
            device: name,
            abilities,
            lifetime_secs,
            idle_secs: None,
            policy: LoginPolicy::Concurrent,
            remember: false,
            ip: None,
            user_agent: None,
            amr: Vec::new(),
        };
        self.sessions
            .issue_token(AuthPrincipal::new(subject).with_tenant(tenant), options)
            .await
    }

    /// 列出 `subject` 名下全部活跃的 Personal Access Token（过滤 Cookie 会话记录）。
    pub async fn list(&self, subject: &str) -> Result<Vec<AuthSessionInfo>, AuthError> {
        let records = self.sessions.sessions(subject).await?;
        Ok(records
            .into_iter()
            .filter(|info| info.kind == AuthKind::Token)
            .collect())
    }

    /// 按记录 ID 撤销单条令牌，返回是否实际撤销了记录。
    pub async fn revoke(&self, subject: &str, token_id: &str) -> Result<bool, AuthError> {
        let removed = self
            .sessions
            .revoke(subject, RevokeScope::Session(token_id.to_owned()))
            .await?;
        Ok(removed > 0)
    }

    /// 按令牌名称撤销该主体的全部同名令牌，返回撤销条数。
    pub async fn revoke_by_name(&self, subject: &str, name: &str) -> Result<u64, AuthError> {
        self.sessions
            .revoke(subject, RevokeScope::Device(name.to_owned()))
            .await
    }

    /// 撤销该主体的全部活跃令牌并断开关联长连接。
    pub async fn revoke_all(&self, subject: &str) -> Result<u64, AuthError> {
        self.sessions.revoke(subject, RevokeScope::All).await
    }
}
