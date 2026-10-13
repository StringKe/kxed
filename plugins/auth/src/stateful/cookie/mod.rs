use super::issuance::Issuance;
use super::{
    now, AuthError, AuthKind, AuthPrincipal, AuthSessionInfo, AuthSessions, AuthStore,
    LoginOptions, RevokeScope, SharedAuthStore, StoredAuthSession, UnavailableCause,
};
use kxed_core::plugin::PluginTasks;
use kxed_core::Identity;
use kxed_plugin_session::{
    clear_authenticated, cycle_id_keep_old, mark_authenticated, Session, SessionKey,
    SessionStoreHandle,
};
use std::sync::{Arc, OnceLock};

mod rebind;
mod retire;

use rebind::cookie_key;
pub(crate) use retire::RetrySlots;
#[cfg(test)]
pub(crate) use retire::RETRY_LIMIT;

/// 各 guard 在同一个 cookie session 里各用一个 key。登录轮换 cookie ID 防会话固定，
/// 同一 session 里其他 guard 的记录随之改绑到新 ID，否则它们的 cookie 复查会失败。
#[derive(Clone)]
pub(crate) struct CookieBinding {
    store: Arc<SessionStoreHandle>,
    key: Arc<str>,
    peers: CookiePeers,
    tasks: PluginTasks,
    retries: RetrySlots,
}

pub(crate) type CookiePeers = Arc<OnceLock<Arc<[CookiePeer]>>>;

pub(crate) struct CookiePeer {
    key: Arc<str>,
    store: SharedAuthStore,
}

pub(crate) fn session_key(guard: &str) -> String {
    format!("kxed.auth.{guard}")
}

impl AuthSessions {
    pub(crate) fn with_cookie_store(
        mut self,
        store: Arc<SessionStoreHandle>,
        peers: CookiePeers,
        tasks: PluginTasks,
        retries: RetrySlots,
    ) -> Self {
        self.cookie = Some(CookieBinding {
            store,
            key: Arc::from(session_key(self.guard.as_str())),
            peers,
            tasks,
            retries,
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
        let mut issuance = Issuance::new(self, &record).with_cookie(session);
        let result = async {
            self.bind(session, &mut record).await?;
            let info = record.info.clone();
            issuance.writing();
            self.persist(record, options.policy).await?;
            self.attach(session, &info.id).await?;
            Ok(info)
        }
        .await;
        issuance.settle(&result).await;
        result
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

    /// 换出新的 session id 并落盘，record 由此带上 cookie id；认证 key 等记录写入确认后由 `attach` 写入。
    async fn bind(
        &self,
        session: &Session,
        record: &mut StoredAuthSession,
    ) -> Result<(), AuthError> {
        let previous = cycle_id_keep_old(session)
            .await
            .map_err(cookie_store_failed)?;
        // 登录后的 record 进入 SessionStore 的已登录池，匿名流量的容量淘汰和存活上限不再作用于它。
        mark_authenticated(session)
            .await
            .map_err(cookie_store_failed)?;
        session.save().await.map_err(cookie_store_failed)?;
        let Some(current) = session.id() else {
            return Err(cookie_store_broken("saved session has no id"));
        };
        record.cookie_id = Some(cookie_key(current));
        self.retire_previous(session, previous, current, false)
            .await
    }

    /// 记录写入回执不确定且撤销失败时，cookie 上没有指向它的 key，存储恢复后它也不能用于认证。
    async fn attach(&self, session: &Session, record: &str) -> Result<(), AuthError> {
        let binding = self.binding()?;
        session
            .insert(&binding.key, record)
            .await
            .map_err(cookie_store_failed)?;
        session.save().await.map_err(cookie_store_failed)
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
            self.unbind(session).await?;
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
        if record.info.kind != AuthKind::Session || record.cookie_id != session.id().map(cookie_key)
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
                    && record.cookie_id == session.id().map(cookie_key)
                {
                    self.revoke(&record.principal.subject, RevokeScope::Session(id))
                        .await?;
                }
            }
        }
        Ok(())
    }

    pub(super) async fn clear(&self, session: &Session) -> Result<(), AuthError> {
        let binding = self.binding()?;
        session
            .remove_value(&binding.key)
            .await
            .map_err(cookie_store_failed)?;
        if !self.any_guard_bound(session).await? {
            return session.flush().await.map_err(cookie_store_failed);
        }
        // 轮换后的新 ID 还没创建成功：save 会另建一个未改绑的 ID 并下发，其他 guard 随之掉线。
        if session.id().is_none() {
            return Ok(());
        }
        session.save().await.map_err(cookie_store_failed)
    }

    /// 认证记录已不存在（撤销、过期，或登录没写成就中断）时只解除本 guard 的绑定，应用写入的 session 数据保留；
    /// 最后一个 guard 解除时 record 回到匿名池。
    async fn unbind(&self, session: &Session) -> Result<(), AuthError> {
        let binding = self.binding()?;
        session
            .remove_value(&binding.key)
            .await
            .map_err(cookie_store_failed)?;
        if !self.any_guard_bound(session).await? {
            clear_authenticated(session)
                .await
                .map_err(cookie_store_failed)?;
        }
        session.save().await.map_err(cookie_store_failed)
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
        let mut issuance = Issuance::new(self, &replacement).with_cookie(session);
        let result = async {
            self.bind(session, &mut replacement).await?;
            let info = replacement.info.clone();
            // 旧记录与新记录在存储的同一账户串行化内互换，旧记录已被并发撤销时不签发新记录。
            let audit = self.audit(Some(&replacement.principal))?;
            issuance.writing();
            if !self.store.replace(&current, replacement, &audit).await? {
                return Err(AuthError::Unauthorized);
            }
            self.attach(session, &info.id).await?;
            Ok(info)
        }
        .await;
        issuance.settle(&result).await;
        result
    }

    /// 长连接没有 cookie 原值，按认证记录里的摘要回读 SessionStore，确认 session 仍指向这条记录。
    pub(super) async fn cookie_valid(&self, record: &StoredAuthSession) -> Result<bool, AuthError> {
        let binding = self.binding()?;
        let Some(cookie) = record
            .cookie_id
            .as_deref()
            .and_then(|cookie| cookie.parse::<SessionKey>().ok())
        else {
            return Err(AuthError::unavailable_by(
                UnavailableCause::StoreCorrupt,
                "session record has no valid cookie key",
            ));
        };
        let value = tokio::time::timeout(
            self.config.operation_timeout,
            binding.store.read(cookie, &binding.key),
        )
        .await
        .map_err(|_| cookie_store_broken("session store read timed out"))?
        .map_err(cookie_store_failed)?;
        Ok(value.as_ref().and_then(|value| value.as_str()) == Some(record.info.id.as_str()))
    }
}

/// backend 错误原文可能带出存储地址与键名，session 层已按类别计数并限频记录，这里只写固定说明。
fn cookie_store_failed<E>(_error: E) -> AuthError {
    cookie_store_broken("session store call failed")
}

fn cookie_store_broken(reason: &'static str) -> AuthError {
    AuthError::unavailable_by(UnavailableCause::CookieStore, reason)
}
