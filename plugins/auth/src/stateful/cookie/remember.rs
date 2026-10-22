use super::cookie_store_failed;
use crate::stateful::{now, AuthStore};
use crate::{AuthError, AuthKind, AuthSessions, StoredAuthSession, UnavailableCause};
use kxed_plugin_session::tower_sessions::cookie::time::OffsetDateTime;
use kxed_plugin_session::{persist_until, Session};

impl AuthSessions {
    /// 「记住我」的 cookie 存活到 session 上最晚到期的那条「记住我」记录，期限从认证记录推出而不是 session 里的标记：
    /// 登录清空 session、换租户与轮换 ID 都在 handler 里重写持久期限，超时提前下发的新 ID cookie 也带着它。
    /// 到期、登出、撤销或安全戳变化时认证记录先失效，cookie 留着也认证不了。`pending` 是还没写进 session 的本 guard 记录。
    pub(super) async fn keep_remembered(
        &self,
        session: &Session,
        pending: Option<&StoredAuthSession>,
    ) -> Result<(), AuthError> {
        let binding = self.binding()?;
        let now = now()?;
        let mut until = pending
            .filter(|record| remembered(record))
            .map(|record| record.info.expires_at);
        for peer in binding.peers.get().iter().flat_map(|peers| peers.iter()) {
            let Some(id) = session
                .get::<String>(&peer.key)
                .await
                .map_err(cookie_store_failed)?
            else {
                continue;
            };
            if let Some(record) = peer.store.load(&id, now, false).await? {
                if remembered(&record) {
                    until = until.max(Some(record.info.expires_at));
                }
            }
        }
        let Some(until) = until else {
            return Ok(());
        };
        let until = OffsetDateTime::from_unix_timestamp(until)
            .map_err(|_| AuthError::unavailable(UnavailableCause::Clock))?;
        persist_until(session, until)
            .await
            .map_err(cookie_store_failed)
    }
}

fn remembered(record: &StoredAuthSession) -> bool {
    record.info.kind == AuthKind::Session && record.info.remember
}
