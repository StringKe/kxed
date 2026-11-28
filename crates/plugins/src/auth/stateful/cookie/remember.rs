use super::cookie_store_failed;
use crate::auth::stateful::{now, AuthStore};
use crate::auth::{AuthError, AuthKind, AuthSessions, StoredAuthSession, UnavailableCause};
use crate::session::tower_sessions::cookie::time::OffsetDateTime;
use crate::session::{persist_until, Session};

impl AuthSessions {
    /// 将会话 Cookie 的持久到期时间对齐至共享会话下所有勾选「记住我」记录（含待绑定的 `pending`）的最晚到期时刻。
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
