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
    /// 不签发新记录时轮换 cookie ID（例如进入两步验证前）；各 guard 已有的登录改绑到新 ID。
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

    /// 新 ID 已 create 成功后才改绑并删除旧 ID：create 失败时旧 ID 与其他 guard 的登录原样保留。
    /// 改绑出错也删除旧 ID，未改绑的认证记录不能凭旧 cookie 继续生效；删除失败时交给 `retry_retirement`：plugin 内在飞至多 `RETRY_LIMIT`（64）个且至多 60s，与密码验证共用的受管 task 名额只占这些；超出时计入 `cookie_store`，旧 cookie 到记录到期或被撤销前仍可认证。
    /// 改绑与删除是 plugin 受管 work：调用方中途被丢弃时剩余部分在受管 task 里跑完、停机 drain 等待它，不会留下一部分 guard 在旧 ID、旧 ID 仍可用；登记失败时两者都不做，回 503。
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
            // 改绑成功的认证记录只认新 ID，残留的旧 record 到期后由存储清除；失败已由 session 存储计数并限频记录。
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

    /// 各 guard 的改绑并发执行，耗时不随 guard 数累加；改绑失败的 guard 从 session 中移除，按未登录处理，
    /// 它们仍绑定旧 ID 的认证记录记入 `dropped`；返回错误时 `dropped` 里仍是已确定改绑失败的那些。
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
