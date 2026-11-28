use super::cookie_store_broken;
use crate::auth::stateful::store::timed::in_background;
use crate::auth::stateful::{now, AuthSessions, AuthStore, RevokeScope, SharedAuthStore};
use crate::session::tower_sessions::session::Id;
use crate::session::SessionReader;
use std::sync::Arc;
use std::time::Duration;
use tokio::sync::Semaphore;
use tokio::time::Instant;

const FIRST_DELAY: Duration = Duration::from_millis(100);
const MAX_DELAY: Duration = Duration::from_secs(10);
const ATTEMPTS: u32 = 8;
const WINDOW: Duration = Duration::from_secs(60);
pub(crate) const RETRY_LIMIT: usize = 64;

#[derive(Clone)]
pub(crate) struct RetrySlots(Arc<Semaphore>);

impl Default for RetrySlots {
    fn default() -> Self {
        Self(Arc::new(Semaphore::new(RETRY_LIMIT)))
    }
}

/// 改绑失败的 `guard` 仍绑定前序 Cookie ID 的认证记录。
pub(super) struct Stranded {
    pub(super) store: SharedAuthStore,
    pub(super) record: String,
}

impl AuthSessions {
    /// 前序会话 ID 删除失败时在受管后台任务中指数退避重试删除该 ID 或逐条撤销滞留记录。
    pub(super) fn retry_retirement(&self, previous: Id, stranded: Vec<Stranded>) {
        let Ok(binding) = self.binding() else {
            return;
        };
        let Ok(slot) = binding.retries.0.clone().try_acquire_owned() else {
            let _ = cookie_store_broken("old cookie id retirement retry limit reached");
            return;
        };
        let sessions = self.clone();
        let store = binding.store.clone();
        let stop = binding.tasks.stop_token();
        let retry = async move {
            let _slot = slot;
            tokio::select! {
                biased;
                _ = stop.cancelled() => {
                    let _ = cookie_store_broken("old cookie id retirement abandoned at shutdown");
                }
                settled = sessions.retire(&store, previous, stranded) => {
                    if !settled {
                        let _ = cookie_store_broken("old cookie id retirement retries exhausted");
                    }
                }
            }
            Ok(())
        };
        if binding
            .tasks
            .spawn("auth-cookie-retirement", in_background(retry))
            .is_err()
        {
            let _ = cookie_store_broken("old cookie id retirement could not be scheduled");
        }
    }

    async fn retire(&self, store: &SessionReader, previous: Id, stranded: Vec<Stranded>) -> bool {
        let attempts = self.attempts(store, previous, stranded);
        tokio::time::timeout_at(Instant::now() + WINDOW, attempts)
            .await
            .unwrap_or(false)
    }

    async fn attempts(
        &self,
        store: &SessionReader,
        previous: Id,
        mut stranded: Vec<Stranded>,
    ) -> bool {
        let bound = super::cookie_key(previous);
        let mut delay = FIRST_DELAY;
        for _ in 0..ATTEMPTS {
            tokio::time::sleep(delay).await;
            if store.delete(previous).await.is_ok() {
                return true;
            }
            // 不用 spawn：撤销要留在 `in_background` 的计时范围内，并随总时限一起放弃。
            let revoked = stranded
                .iter()
                .map(|guard| self.revoke_stranded(guard, &bound));
            let settled = futures_util::future::join_all(revoked).await;
            stranded = stranded
                .into_iter()
                .zip(settled)
                .filter_map(|(guard, settled)| (!settled).then_some(guard))
                .collect();
            if stranded.is_empty() {
                return true;
            }
            delay = (delay * 2).min(MAX_DELAY);
        }
        false
    }

    #[cfg(test)]
    pub(crate) fn idle_retry_slots(&self) -> usize {
        self.cookie
            .as_ref()
            .map_or(0, |cookie| cookie.retries.0.available_permits())
    }

    #[cfg(test)]
    pub(crate) fn stop_token(&self) -> Option<kxed_core::plugin::PluginStopToken> {
        self.cookie.as_ref().map(|cookie| cookie.tasks.stop_token())
    }

    async fn revoke_stranded(&self, guard: &Stranded, previous: &str) -> bool {
        let Ok(now) = now() else {
            return false;
        };
        let record = match guard.store.load(&guard.record, now, false).await {
            Ok(Some(record)) if record.cookie_id.as_deref() == Some(previous) => record,
            Ok(_) => return true,
            Err(_) => return false,
        };
        let Ok(audit) = self.audit(None) else {
            return false;
        };
        let scope = RevokeScope::Session(guard.record.clone());
        guard
            .store
            .revoke(&record.principal.subject, scope, &audit)
            .await
            .is_ok()
    }
}
