use super::{
    now, AuthError, AuthKind, AuthPrincipal, AuthSessionInfo, AuthSessions, LoginOptions,
    RevokeScope, StoredAuthSession,
};
use kxed_core::Identity;
use kxed_plugin_session::{Session, SessionStoreHandle};
use std::sync::Arc;

const KEY: &str = "kxed.auth.session";

impl AuthSessions {
    pub(crate) fn with_cookie_store(mut self, store: Arc<SessionStoreHandle>) -> Self {
        self.cookie_store = Some(store);
        self
    }

    pub fn supports_sessions(&self) -> bool {
        self.cookie_store.is_some()
    }

    pub async fn login(
        &self,
        session: &Session,
        principal: AuthPrincipal,
        options: LoginOptions,
    ) -> Result<AuthSessionInfo, AuthError> {
        if !self.supports_sessions() {
            return Err(AuthError::Unavailable);
        }
        let mut record = self.prepare(principal, AuthKind::Session, &options)?;
        if !self.principal_valid(&record).await? {
            return Err(AuthError::Unauthorized);
        }
        self.logout(session).await?;
        self.bind(session, &mut record).await?;
        let info = record.info.clone();
        if let Err(error) = self.persist(record, options.policy).await {
            session.flush().await.map_err(|_| AuthError::Unavailable)?;
            return Err(error);
        }
        Ok(info)
    }

    async fn bind(
        &self,
        session: &Session,
        record: &mut StoredAuthSession,
    ) -> Result<(), AuthError> {
        session
            .cycle_id()
            .await
            .map_err(|_| AuthError::Unavailable)?;
        session
            .insert(KEY, &record.info.id)
            .await
            .map_err(|_| AuthError::Unavailable)?;
        session.save().await.map_err(|_| AuthError::Unavailable)?;
        record.cookie_id = session.id().map(|id| id.to_string());
        if record.cookie_id.is_none() {
            return Err(AuthError::Unavailable);
        }
        Ok(())
    }

    pub async fn authenticate_session(
        &self,
        session: &Session,
    ) -> Result<Option<Identity>, AuthError> {
        if !self.supports_sessions() {
            return Err(AuthError::Unavailable);
        }
        let Some(id) = session
            .get::<String>(KEY)
            .await
            .map_err(|_| AuthError::Unavailable)?
        else {
            return Ok(None);
        };
        let Some(record) = self.valid_record(&id, true).await? else {
            return Ok(None);
        };
        if record.info.kind != AuthKind::Session
            || record.cookie_id != session.id().map(|id| id.to_string())
        {
            return Ok(None);
        }
        record.identity().map(Some)
    }

    pub async fn logout(&self, session: &Session) -> Result<(), AuthError> {
        if let Some(id) = session
            .get::<String>(KEY)
            .await
            .map_err(|_| AuthError::Unavailable)?
        {
            if let Some(record) = self.store.load(&id, now()?, false).await? {
                if record.info.kind == AuthKind::Session
                    && record.cookie_id == session.id().map(|id| id.to_string())
                {
                    self.revoke(&record.principal.subject, RevokeScope::Session(id))
                        .await?;
                }
            }
        }
        // 先撤销身份，再删除 cookie 数据；并发请求晚到的 session save 不能恢复登录态。
        session.flush().await.map_err(|_| AuthError::Unavailable)
    }

    pub async fn change_session_tenant(
        &self,
        session: &Session,
        tenant: Option<String>,
    ) -> Result<AuthSessionInfo, AuthError> {
        let identity = self
            .authenticate_session(session)
            .await?
            .ok_or(AuthError::Unauthorized)?;
        let current = identity.auth_session().ok_or(AuthError::Unauthorized)?;
        let mut record = self
            .valid_record(current, false)
            .await?
            .ok_or(AuthError::Unauthorized)?;
        record.principal.tenant = tenant;
        let lifetime = record
            .info
            .expires_at
            .checked_sub(now()?)
            .filter(|value| *value > 0)
            .ok_or(AuthError::Unauthorized)? as u64;
        let options = LoginOptions {
            device: record.info.device,
            abilities: record.info.abilities,
            lifetime_seconds: Some(lifetime),
            idle_seconds: Some(record.info.idle_seconds.min(lifetime)),
            ..LoginOptions::default()
        };
        let mut replacement = self.prepare(record.principal, AuthKind::Session, &options)?;
        if !self.principal_valid(&replacement).await? {
            return Err(AuthError::Unauthorized);
        }
        session.flush().await.map_err(|_| AuthError::Unavailable)?;
        self.bind(session, &mut replacement).await?;
        let info = replacement.info.clone();
        // 旧记录与新记录在存储的同一账户串行化内互换，旧记录已被并发撤销时不签发新记录。
        let result = self.store.replace(current, replacement, now()?).await;
        if result != Ok(true) {
            session.flush().await.map_err(|_| AuthError::Unavailable)?;
        }
        match result? {
            true => Ok(info),
            false => Err(AuthError::Unauthorized),
        }
    }

    pub(super) async fn cookie_valid(&self, record: &StoredAuthSession) -> Result<bool, AuthError> {
        let store = self.cookie_store.as_ref().ok_or(AuthError::Unavailable)?;
        let Some(cookie) = &record.cookie_id else {
            return Err(AuthError::Unavailable);
        };
        let value = tokio::time::timeout(
            std::time::Duration::from_secs(self.config.operation_timeout_seconds),
            store.read(cookie, KEY),
        )
        .await
        .map_err(|_| AuthError::Unavailable)?
        .map_err(|_| AuthError::Unavailable)?;
        Ok(value.as_ref().and_then(|value| value.as_str()) == Some(record.info.id.as_str()))
    }
}
