use super::retire::Stranded;
use super::{cookie_store_broken, cookie_store_failed};
use crate::stateful::{now, AuthError, AuthSessions, AuthStore};
use kxed_plugin_session::tower_sessions::session::Id;
use kxed_plugin_session::{clear_authenticated, cycle_id_keep_old, Session, SessionKey};

/// 认证记录的 `cookie_id` 存 session id 的摘要，与 SessionStore 的存储键一致；库里拼不出 cookie。
pub(super) fn cookie_key(id: Id) -> String {
    SessionKey::of(&id).to_string()
}

impl AuthSessions {
    /// 在不签发新记录的前提下轮换会话 Cookie ID，并将共享 Cookie 下各 guard 已有登录记录同步改绑至新 ID。
    pub async fn cycle_session(&self, session: &Session) -> Result<(), AuthError> {
        self.binding()?;
        let previous = cycle_id_keep_old(session)
            .await
            .map_err(cookie_store_failed)?;
        self.keep_remembered(session, None).await?;
        session.save().await.map_err(cookie_store_failed)?;
        let Some(current) = session.id() else {
            return Err(cookie_store_broken("saved session has no id"));
        };
        self.retire_previous(session, previous, current, true).await
    }

    /// 新会话 ID 创建落盘后在可分离受管任务中并发改绑各 `guard` 记录并删除前序会话 ID；删除失败且存在改绑失败记录时移交 `retry_retirement` 退避清理（上限 64 个并发、60 秒窗口）。
    pub(super) async fn retire_previous(
        &self,
        session: &Session,
        previous: Option<Id>,
        current: Id,
        include_self: bool,
    ) -> Result<(), AuthError> {
        let binding = self.binding()?;
        let Some(previous) = previous.filter(|previous| *previous != current) else {
            return Ok(());
        };
        let sessions = self.clone();
        let session = session.clone();
        let store = binding.store.clone();
        let retiring = async move {
            let mut stranded = Vec::new();
            let rebound = sessions
                .rebind_peers(
                    &session,
                    &cookie_key(previous),
                    &cookie_key(current),
                    include_self,
                    &mut stranded,
                )
                .await;
            // 改绑成功的认证记录只认新 ID，残留的前序记录到期后由存储清除；失败已由 session 存储计数并限频记录。
            if store.delete(previous).await.is_err() && !stranded.is_empty() {
                sessions.retry_retirement(previous, stranded);
            }
            rebound
        };
        binding
            .tasks
            .detachable("auth-cookie-rebind", retiring)
            .map_err(|_| cookie_store_broken("cookie rebind could not be scheduled"))?
            .await
            .unwrap_or_else(|_| Err(cookie_store_broken("cookie rebind was aborted at shutdown")))
    }

    /// 并发改绑共享会话下的各 `guard` 记录；改绑失败的 `guard` 从会话中移除并将滞留前序 ID 的记录收集至 `dropped`。
    pub(super) async fn rebind_peers(
        &self,
        session: &Session,
        from: &str,
        to: &str,
        include_self: bool,
        dropped: &mut Vec<Stranded>,
    ) -> Result<(), AuthError> {
        let binding = self.binding()?;
        let Some(peers) = binding.peers.get() else {
            return Ok(());
        };
        let now = now()?;
        let mut rebinds = Vec::new();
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
            let stranded = Stranded {
                store: peer.store.clone(),
                record: id.clone(),
            };
            let (store, from, to) = (peer.store.clone(), from.to_owned(), to.to_owned());
            let rebind = tokio::spawn(async move { store.rebind(&id, &from, &to, now).await });
            rebinds.push((peer.key.clone(), stranded, rebind));
        }
        for (key, stranded, rebind) in rebinds {
            let rebound = match rebind.await {
                Ok(rebound) => rebound == Ok(true),
                Err(error) if error.is_panic() => std::panic::resume_unwind(error.into_panic()),
                Err(_) => false,
            };
            if !rebound {
                dropped.push(stranded);
                session
                    .remove_value(&key)
                    .await
                    .map_err(cookie_store_failed)?;
            }
        }
        if !dropped.is_empty() {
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

    pub(super) async fn any_guard_bound(&self, session: &Session) -> Result<bool, AuthError> {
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
