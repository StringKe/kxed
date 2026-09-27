use super::{
    now, AuthError, AuthKind, AuthPrincipal, AuthSessionInfo, AuthSessions, AuthStore,
    LoginOptions, RevokeScope, StoredAuthSession, UnavailableCause,
};
use kxed_core::Identity;
use kxed_plugin_session::{Session, SessionStoreHandle};
use std::sync::{Arc, OnceLock};

/// 各 guard 在同一个 cookie session 里各用一个 key。登录轮换 cookie ID 防会话固定，
/// 同一 session 里其他 guard 的记录随之改绑到新 ID，否则它们的 cookie 复查会失败。
#[derive(Clone)]
pub(crate) struct CookieBinding {
    store: Arc<SessionStoreHandle>,
    key: Arc<str>,
    peers: CookiePeers,
}

pub(crate) type CookiePeers = Arc<OnceLock<Arc<[CookiePeer]>>>;

pub(crate) struct CookiePeer {
    key: Arc<str>,
    store: Arc<dyn AuthStore>,
}

pub(crate) fn session_key(guard: &str) -> String {
    format!("kxed.auth.{guard}")
}

impl AuthSessions {
    pub(crate) fn with_cookie_store(
        mut self,
        store: Arc<SessionStoreHandle>,
        peers: CookiePeers,
    ) -> Self {
        self.cookie = Some(CookieBinding {
            store,
            key: Arc::from(session_key(self.guard.as_str())),
            peers,
        });
        self
    }

    pub(crate) fn cookie_peer(&self) -> Option<CookiePeer> {
        let cookie = self.cookie.as_ref()?;
        Some(CookiePeer {
            key: cookie.key.clone(),
            store: self.store.clone(),
        })
    }

    pub fn supports_sessions(&self) -> bool {
        self.cookie.is_some()
    }

    fn binding(&self) -> Result<&CookieBinding, AuthError> {
        self.cookie
            .as_ref()
            .ok_or_else(|| AuthError::unavailable_by(UnavailableCause::CookieUnbound, &self.guard))
    }

    pub async fn login(
        &self,
        session: &Session,
        principal: AuthPrincipal,
        options: LoginOptions,
    ) -> Result<AuthSessionInfo, AuthError> {
        self.binding()?;
        let mut record = self.prepare(principal, AuthKind::Session, &options)?;
        if !self.principal_valid(&record).await? {
            return Err(AuthError::Unauthorized);
        }
        self.revoke_cookie_record(session).await?;
        self.reset(session).await?;
        self.bind(session, &mut record).await?;
        let info = record.info.clone();
        if let Err(error) = self.persist(record, options.policy).await {
            self.clear(session).await?;
            return Err(error);
        }
        Ok(info)
    }

    /// 登录后的 session 只带各 guard 的认证 key：匿名阶段的 CSRF token 等数据不跨越登录，
    /// 结果也不取决于其他 guard 是否已登录。
    async fn reset(&self, session: &Session) -> Result<(), AuthError> {
        let binding = self.binding()?;
        let mut kept = Vec::new();
        for peer in binding.peers.get().iter().flat_map(|peers| peers.iter()) {
            if peer.key == binding.key {
                continue;
            }
            if let Some(value) = session
                .get_value(&peer.key)
                .await
                .map_err(cookie_store_failed)?
            {
                kept.push((peer.key.clone(), value));
            }
        }
        session.clear().await;
        for (key, value) in kept {
            session
                .insert_value(&key, value)
                .await
                .map_err(cookie_store_failed)?;
        }
        Ok(())
    }

    async fn bind(
        &self,
        session: &Session,
        record: &mut StoredAuthSession,
    ) -> Result<(), AuthError> {
        let binding = self.binding()?;
        let previous = session.id().map(|id| id.to_string());
        session.cycle_id().await.map_err(cookie_store_failed)?;
        session
            .insert(&binding.key, &record.info.id)
            .await
            .map_err(cookie_store_failed)?;
        session.save().await.map_err(cookie_store_failed)?;
        record.cookie_id = session.id().map(|id| id.to_string());
        let Some(current) = record.cookie_id.as_deref() else {
            return Err(cookie_store_failed("saved session has no id"));
        };
        if let Some(previous) = previous.filter(|previous| previous != current) {
            self.rebind_peers(session, &previous, current, false)
                .await?;
        }
        Ok(())
    }

    /// 不签发新记录时轮换 cookie ID（例如进入二次验证前）；各 guard 已有的登录改绑到新 ID。
    pub async fn cycle_session(&self, session: &Session) -> Result<(), AuthError> {
        self.binding()?;
        let previous = session.id().map(|id| id.to_string());
        session.cycle_id().await.map_err(cookie_store_failed)?;
        session.save().await.map_err(cookie_store_failed)?;
        let current = session.id().map(|id| id.to_string());
        match (previous, current) {
            (Some(previous), Some(current)) if previous != current => {
                self.rebind_peers(session, &previous, &current, true).await
            }
            _ => Ok(()),
        }
    }

    /// 改绑失败的 guard 从 session 中移除，按未登录处理，不让它继续引用旧 cookie ID。
    async fn rebind_peers(
        &self,
        session: &Session,
        from: &str,
        to: &str,
        include_self: bool,
    ) -> Result<(), AuthError> {
        let binding = self.binding()?;
        let Some(peers) = binding.peers.get() else {
            return Ok(());
        };
        let mut dropped = false;
        for peer in peers
            .iter()
            .filter(|peer| include_self || peer.key != binding.key)
        {
            let Some(id) = session
                .get::<String>(&peer.key)
                .await
                .map_err(cookie_store_failed)?
            else {
                continue;
            };
            if peer.store.rebind(&id, from, to, now()?).await != Ok(true) {
                session
                    .remove_value(&peer.key)
                    .await
                    .map_err(cookie_store_failed)?;
                dropped = true;
            }
        }
        if dropped {
            session.save().await.map_err(cookie_store_failed)?;
        }
        Ok(())
    }

    pub async fn authenticate_session(
        &self,
        session: &Session,
    ) -> Result<Option<Identity>, AuthError> {
        match self.session_record(session).await? {
            Some(record) => record.identity().map(Some),
            None => Ok(None),
        }
    }

    async fn session_record(
        &self,
        session: &Session,
    ) -> Result<Option<StoredAuthSession>, AuthError> {
        let binding = self.binding()?;
        let Some(id) = session
            .get::<String>(&binding.key)
            .await
            .map_err(cookie_store_failed)?
        else {
            return Ok(None);
        };
        let Some(record) = self.load_record(&id).await? else {
            return Ok(None);
        };
        // 记录 ID 刚从本 session 读出，再核对 session ID 就证明了绑定，不必像长连接复查那样回读
        // SessionStore；logout 先撤销记录，reread 会看到撤销。
        if !self.owned_and_valid(&record).await? {
            return Ok(None);
        }
        let Some(record) = self.reread(record, true).await? else {
            return Ok(None);
        };
        if record.info.kind != AuthKind::Session
            || record.cookie_id != session.id().map(|id| id.to_string())
        {
            return Ok(None);
        }
        Ok(Some(record))
    }

    /// 只退出本 guard；其他 guard 仍登录时保留 cookie session，最后一个 guard 退出时清空整个 session。
    pub async fn logout(&self, session: &Session) -> Result<(), AuthError> {
        self.revoke_cookie_record(session).await?;
        // 先撤销身份，再删除 cookie 数据；并发请求晚到的 session save 不能恢复登录态。
        self.clear(session).await
    }

    async fn revoke_cookie_record(&self, session: &Session) -> Result<(), AuthError> {
        let binding = self.binding()?;
        if let Some(id) = session
            .get::<String>(&binding.key)
            .await
            .map_err(cookie_store_failed)?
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
        Ok(())
    }

    async fn clear(&self, session: &Session) -> Result<(), AuthError> {
        let binding = self.binding()?;
        session
            .remove_value(&binding.key)
            .await
            .map_err(cookie_store_failed)?;
        let mut others = false;
        for peer in binding.peers.get().iter().flat_map(|peers| peers.iter()) {
            others |= session
                .get_value(&peer.key)
                .await
                .map_err(cookie_store_failed)?
                .is_some();
        }
        if others {
            session.save().await
        } else {
            session.flush().await
        }
        .map_err(cookie_store_failed)
    }

    pub async fn change_session_tenant(
        &self,
        session: &Session,
        tenant: Option<String>,
    ) -> Result<AuthSessionInfo, AuthError> {
        let binding = self.binding()?;
        let mut record = self
            .session_record(session)
            .await?
            .ok_or(AuthError::Unauthorized)?;
        let current = record.info.id.clone();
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
        session
            .remove_value(&binding.key)
            .await
            .map_err(cookie_store_failed)?;
        self.bind(session, &mut replacement).await?;
        let info = replacement.info.clone();
        // 旧记录与新记录在存储的同一账户串行化内互换，旧记录已被并发撤销时不签发新记录。
        let audit = self.audit(Some(&replacement.principal))?;
        let result = self.store.replace(&current, replacement, &audit).await;
        if result != Ok(true) {
            self.clear(session).await?;
        }
        match result? {
            true => Ok(info),
            false => Err(AuthError::Unauthorized),
        }
    }

    pub(super) async fn cookie_valid(&self, record: &StoredAuthSession) -> Result<bool, AuthError> {
        let binding = self.binding()?;
        let Some(cookie) = &record.cookie_id else {
            return Err(AuthError::unavailable_by(
                UnavailableCause::StoreCorrupt,
                "session record has no cookie id",
            ));
        };
        let value = tokio::time::timeout(
            std::time::Duration::from_secs(self.config.operation_timeout_seconds),
            binding.store.read(cookie, &binding.key),
        )
        .await
        .map_err(cookie_store_failed)?
        .map_err(cookie_store_failed)?;
        Ok(value.as_ref().and_then(|value| value.as_str()) == Some(record.info.id.as_str()))
    }
}

fn cookie_store_failed(error: impl std::fmt::Display) -> AuthError {
    AuthError::unavailable_by(UnavailableCause::CookieStore, error)
}
