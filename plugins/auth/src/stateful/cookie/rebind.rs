use super::cookie_store_failed;
use crate::stateful::{now, AuthError, AuthSessions};
use kxed_plugin_session::{clear_authenticated, Session};

impl AuthSessions {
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
    pub(super) async fn rebind_peers(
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
            // 最后一个登录被移除后 record 回到匿名池，不能凭残留标记继续占用已登录容量。
            if !self.any_guard_bound(session).await? {
                clear_authenticated(session)
                    .await
                    .map_err(cookie_store_failed)?;
            }
            session.save().await.map_err(cookie_store_failed)?;
        }
        Ok(())
    }

    async fn any_guard_bound(&self, session: &Session) -> Result<bool, AuthError> {
        let binding = self.binding()?;
        let peers = binding.peers.get();
        let keys: Vec<_> = std::iter::once(binding.key.clone())
            .chain(
                peers
                    .iter()
                    .flat_map(|peers| peers.iter())
                    .map(|peer| peer.key.clone()),
            )
            .collect();
        for key in keys {
            if session
                .get_value(&key)
                .await
                .map_err(cookie_store_failed)?
                .is_some()
            {
                return Ok(true);
            }
        }
        Ok(false)
    }
}
