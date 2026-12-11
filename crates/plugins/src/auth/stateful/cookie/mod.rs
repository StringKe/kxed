use super::issuance::Issuance;
use super::{
    now, AuthError, AuthKind, AuthPrincipal, AuthSessionInfo, AuthSessions, AuthStore,
    LoginOptions, RevokeScope, SharedAuthStore, StoredAuthSession, UnavailableCause,
};
use crate::auth::AuthEvent;
use crate::session::{
    clear_authenticated, cycle_id_keep_old, mark_authenticated, Session, SessionReader,
};
use kxed_core::plugin::PluginTasks;
use std::sync::{Arc, OnceLock};

mod impersonate;
mod rebind;
mod remember;
mod retire;
mod tenant;
mod verify;

use rebind::cookie_key;
pub(crate) use retire::RetrySlots;
#[cfg(test)]
pub(crate) use retire::RETRY_LIMIT;

/// 各 guard 在共享会话 Cookie 中使用独立键名；登录轮换会话 ID 时将同一会话下其他 guard 的认证记录同步改绑至新 ID。
#[derive(Clone)]
pub(crate) struct CookieBinding {
    pub(super) store: Arc<SessionReader>,
    pub(super) key: Arc<str>,
    pub(super) peers: CookiePeers,
    pub(super) tasks: PluginTasks,
    pub(super) retries: RetrySlots,
}

pub(crate) type CookiePeers = Arc<OnceLock<Arc<[CookiePeer]>>>;

pub(crate) struct CookiePeer {
    pub(super) key: Arc<str>,
    pub(super) store: SharedAuthStore,
}

pub(crate) fn session_key(guard: &str) -> String {
    format!("kxed.auth.{guard}")
}

impl AuthSessions {
    pub(crate) fn with_cookie_store(
        mut self,
        store: Arc<SessionReader>,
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

    /// 该 guard 是否已绑定基于会话 Cookie 的有状态登录。
    pub fn supports_sessions(&self) -> bool {
        self.cookie.is_some()
    }

    pub(super) fn binding(&self) -> Result<&CookieBinding, AuthError> {
        self.cookie.as_ref().ok_or_else(|| {
            AuthError::unavailable_detailed(UnavailableCause::CookieUnbound, &self.guard)
        })
    }

    /// 在 `session` 上建立本 guard 的登录会话，轮换会话 ID、清空匿名阶段会话数据并持久化认证记录。
    pub async fn login(
        &self,
        session: &Session,
        principal: AuthPrincipal,
        options: LoginOptions,
    ) -> Result<AuthSessionInfo, AuthError> {
        if principal.impersonation.is_some() {
            return Err(AuthError::Invalid);
        }
        self.establish(session, principal, options, false).await
    }

    /// `park` 为 `true` 时保留 Cookie 上已绑定的操作者记录供退出模拟时恢复；普通登录先撤销已有记录。
    pub(super) async fn establish(
        &self,
        session: &Session,
        principal: AuthPrincipal,
        options: LoginOptions,
        park: bool,
    ) -> Result<AuthSessionInfo, AuthError> {
        self.binding()?;
        let mut record = self.prepare(principal, AuthKind::Session, &options)?;
        if !self.is_principal_valid(&record).await? {
            self.login_failed(Some(&record.principal.subject));
            return Err(AuthError::Unauthorized);
        }
        if !park {
            self.revoke_cookie_record(session).await?;
        }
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
        let info = result?;
        self.events.emit(|actor| AuthEvent::LoggedIn {
            guard: self.guard.clone(),
            subject: info.subject.clone(),
            tenant: info.tenant.clone(),
            remember: info.remember,
            actor: self.issuer(actor, &info.subject),
        });
        Ok(info)
    }

    /// 清空匿名阶段的 CSRF 令牌等临时数据，仅保留其他 guard 的认证键与本 guard 的登录页回跳地址。
    async fn reset(&self, session: &Session) -> Result<(), AuthError> {
        let binding = self.binding()?;
        let keys: Vec<_> = binding
            .peers
            .get()
            .iter()
            .flat_map(|peers| peers.iter())
            .filter(|peer| peer.key != binding.key)
            .map(|peer| peer.key.clone())
            .chain([Arc::from(crate::auth::login_page::intended::intended_key(
                &self.guard,
            ))])
            .collect();
        let mut kept = Vec::new();
        for key in keys {
            if let Some(value) = session.get_value(&key).await.map_err(cookie_store_failed)? {
                kept.push((key, value));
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

    /// 轮换生成新会话 ID 并落盘，使认证记录绑定新 Cookie 摘要；认证键待记录持久化成功后再由 `attach` 写入。
    async fn bind(
        &self,
        session: &Session,
        record: &mut StoredAuthSession,
    ) -> Result<(), AuthError> {
        let previous = cycle_id_keep_old(session)
            .await
            .map_err(cookie_store_failed)?;
        // 标记进入 SessionStore 已认证池，不受匿名流量的容量淘汰与存活上限约束。
        mark_authenticated(session)
            .await
            .map_err(cookie_store_failed)?;
        self.keep_remembered(session, Some(&*record)).await?;
        session.save().await.map_err(cookie_store_failed)?;
        let Some(current) = session.id() else {
            return Err(cookie_store_broken("saved session has no id"));
        };
        record.cookie_id = Some(cookie_key(current));
        self.retire_previous(session, previous, current, false)
            .await
    }

    async fn attach(&self, session: &Session, record: &str) -> Result<(), AuthError> {
        let binding = self.binding()?;
        session
            .insert(&binding.key, record)
            .await
            .map_err(cookie_store_failed)?;
        session.save().await.map_err(cookie_store_failed)
    }

    /// 退出本 guard 登录并发送 `AuthEvent::LoggedOut`；其他 guard 仍在线时保留共享 Cookie 会话，全部退出后清空整个会话。
    pub async fn logout(&self, session: &Session) -> Result<(), AuthError> {
        if let Some(subject) = self.revoke_cookie_record(session).await? {
            self.logged_out(&subject);
        }
        // 先撤销认证记录再清理会话键，防止并发请求的晚到保存恢复已退出的登录态。
        self.clear(session).await
    }

    async fn revoke_cookie_record(&self, session: &Session) -> Result<Option<String>, AuthError> {
        let binding = self.binding()?;
        let Some(id) = session
            .get::<String>(&binding.key)
            .await
            .map_err(cookie_store_failed)?
        else {
            return Ok(None);
        };
        let Some(record) = self.store.load(&id, now()?, false).await? else {
            return Ok(None);
        };
        if record.info.kind != AuthKind::Session || record.cookie_id != session.id().map(cookie_key)
        {
            return Ok(None);
        }
        let subject = record.principal.subject;
        let revoked = self
            .revoke_records(&subject, RevokeScope::Session(id))
            .await?;
        Ok((revoked != 0).then_some(subject))
    }

    pub(super) async fn clear(&self, session: &Session) -> Result<(), AuthError> {
        crate::auth::stateful::request_cache::invalidate();
        let binding = self.binding()?;
        session
            .remove_value(&binding.key)
            .await
            .map_err(cookie_store_failed)?;
        if !self.any_guard_bound(session).await? {
            return session.flush().await.map_err(cookie_store_failed);
        }
        if session.id().is_none() {
            return Ok(());
        }
        session.save().await.map_err(cookie_store_failed)
    }

    /// 认证记录已失效时仅解除本 guard 键绑定并保留应用会话数据；全部 guard 解绑后将记录退回匿名池。
    pub(super) async fn unbind(&self, session: &Session) -> Result<(), AuthError> {
        crate::auth::stateful::request_cache::invalidate();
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
}

/// 屏蔽后端驱动错误原文中的存储地址与键名，统一映射为固定说明。
pub(super) fn cookie_store_failed<E>(_error: E) -> AuthError {
    cookie_store_broken("session store call failed")
}

pub(super) fn cookie_store_broken(reason: &'static str) -> AuthError {
    AuthError::unavailable_detailed(UnavailableCause::CookieStore, reason)
}
