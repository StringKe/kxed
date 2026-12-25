use super::rebind::cookie_key;
use super::{cookie_store_broken, cookie_store_failed};
use crate::auth::{AuthError, AuthKind, AuthSessions, StoredAuthSession, UnavailableCause};
use crate::session::{Session, SessionKey};
use kxed_core::Identity;

impl AuthSessions {
    /// 校验当前 HTTP 请求 `session` 上绑定的本 guard 登录记录并返回认证身份；未登录或记录已失效时返回 `Ok(None)`。
    pub async fn authenticate_session(
        &self,
        session: &Session,
    ) -> Result<Option<Identity>, AuthError> {
        match self.session_record(session).await? {
            Some(record) => record.identity().map(Some),
            None => Ok(None),
        }
    }

    /// 校验当前 HTTP 请求 `session` 的登录记录，并额外标记是否清除了已失效/被吊销的旧认证绑定。
    pub(crate) async fn authenticate_session_outcome(
        &self,
        session: &Session,
    ) -> Result<(Option<Identity>, bool), AuthError> {
        let binding = self.binding()?;
        let had_binding = session
            .get::<String>(&binding.key)
            .await
            .map_err(cookie_store_failed)?
            .is_some();
        match self.session_record(session).await? {
            Some(record) => Ok((Some(record.identity()?), false)),
            None => Ok((None, had_binding)),
        }
    }

    /// 供同进程下游（如 OIDC 主体适配器）获取当前请求的已校验 Cookie 会话记录：
    /// 优先复用本次请求的认证缓存（兼容 `session.backend = "cookie"`），未命中时按当前 `session` 或存储回读。
    #[cfg(all(feature = "identity", feature = "auth-oauth-provider"))]
    pub(crate) async fn session_record_for_request(
        &self,
        id: &str,
        session: Option<&Session>,
    ) -> Result<Option<StoredAuthSession>, AuthError> {
        if let Some(record) =
            crate::auth::stateful::request_cache::get_valid(&self.guard, id, false)
        {
            return Ok(Some(record));
        }
        if let Some(sess) = session {
            let record = self.session_record(sess).await?;
            return Ok(record.filter(|r| r.info.id == id));
        }
        self.valid_record(id, false).await
    }

    pub(super) async fn session_record(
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
        let expected_cookie = session.id().map(cookie_key);
        if let Some(cached) = crate::auth::stateful::request_cache::get(&self.guard, &id)
            && cached.touched
            && cached.record.info.kind == AuthKind::Session
            && cached.record.cookie_id == expected_cookie
        {
            return Ok(Some(cached.record));
        }
        let Some(record) = self.load_record(&id).await? else {
            self.unbind(session).await?;
            return Ok(None);
        };
        // 请求内已直接从当前 `session` 读出记录 ID，核对 `cookie_id` 摘要与重读存储即可证明绑定有效且未被并发撤销。
        if !self.is_owned_and_valid(&record).await? {
            return Ok(None);
        }
        let Some(record) = self.reread(record, true).await? else {
            return Ok(None);
        };
        if record.info.kind != AuthKind::Session || record.cookie_id != expected_cookie {
            return Ok(None);
        }
        crate::auth::stateful::request_cache::insert(
            &self.guard,
            crate::auth::stateful::request_cache::CachedSession {
                record: record.clone(),
                cookie_verified: true,
                touched: true,
            },
        );
        Ok(Some(record))
    }

    /// 加密 Cookie 后端没有服务端会话行，复查握手绑定、凭据期限和最新的认证记录。
    pub(crate) async fn recheck_cookie(
        &self,
        identity: &Identity,
        cookie: &crate::session::VerifiedCookie,
        touch: bool,
    ) -> Result<bool, AuthError> {
        let Some(id) = identity.auth_session() else {
            return Ok(false);
        };
        let bound = |record: &StoredAuthSession| {
            record.info.kind == AuthKind::Session
                && record.cookie_id.as_deref() == Some(cookie.key.as_str())
                && cookie.expires_at > time::OffsetDateTime::now_utc().unix_timestamp()
        };
        let Some(record) = self.load_record(id).await? else {
            return Ok(false);
        };
        if !bound(&record) || !self.is_owned_and_valid(&record).await? {
            return Ok(false);
        }
        let Some(record) = self.reread(record, touch).await? else {
            return Ok(false);
        };
        Ok(bound(&record) && record.identity()? == *identity)
    }

    /// 服务端后端按认证记录保存的 `SessionKey` 摘要回读会话存储核对指向一致。
    pub(in crate::auth::stateful) async fn is_cookie_valid(
        &self,
        record: &StoredAuthSession,
    ) -> Result<bool, AuthError> {
        let binding = self.binding()?;
        let Some(cookie) = record
            .cookie_id
            .as_deref()
            .and_then(|cookie| cookie.parse::<SessionKey>().ok())
        else {
            return Err(AuthError::unavailable_detailed(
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
