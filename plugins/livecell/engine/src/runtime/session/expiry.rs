use crate::runtime::{unwind, LivecellRuntime, RuntimeInner};
use std::time::Instant;

impl RuntimeInner {
    fn expired_page_candidates(&self, now: Instant) -> Vec<(String, String)> {
        self.sessions
            .lock()
            .expect("Livecell sessions")
            .iter()
            .flat_map(|(session, state)| {
                state
                    .pages
                    .iter()
                    .filter(|(_, lease)| {
                        !lease.is_live(now, self.config.resume_ttl, self.config.connection_ttl)
                    })
                    .map(|(page, _)| (session.clone(), page.clone()))
                    .collect::<Vec<_>>()
            })
            .collect()
    }

    fn expire_page_membership(&self, session: &str, page: &str, now: Instant) -> bool {
        let mut sessions = self.sessions.lock().expect("Livecell sessions");
        let expired = sessions
            .get(session)
            .and_then(|state| state.pages.get(page))
            .is_some_and(|lease| {
                !lease.is_live(now, self.config.resume_ttl, self.config.connection_ttl)
            });
        if !expired {
            return false;
        }
        let remove_session = {
            let state = sessions.get_mut(session).expect("checked Livecell session");
            state.pages.remove(page);
            for notification in &mut state.notifications {
                notification.visible_pages.remove(page);
            }
            state.pages.is_empty()
        };
        if remove_session {
            sessions.remove(session);
        }
        true
    }
}

impl LivecellRuntime {
    /// 全量扫描只由宿主按 `sweep_interval` 周期调用；命令与推送热路径只复核自己涉及的 page。
    pub async fn sweep_expired(&self) -> usize {
        let now = Instant::now();
        let candidates = self.inner.expired_page_candidates(now);
        self.expire_candidates(candidates, now).await
    }

    pub(in crate::runtime) async fn expire_page_if_stale(&self, page: &str) {
        let state = self
            .inner
            .pages
            .lock()
            .expect("Livecell pages")
            .get(page)
            .cloned();
        let Some(state) = state else {
            return;
        };
        let Ok(session) = state.try_lock().map(|state| state.session.clone()) else {
            return;
        };
        self.expire_candidates(vec![(session, page.to_string())], Instant::now())
            .await;
    }

    pub(in crate::runtime) async fn expire_stale_subscribers(
        &self,
        targets: &std::collections::HashMap<String, std::collections::HashSet<String>>,
    ) {
        let now = Instant::now();
        let stale: Vec<(String, String)> = {
            let sessions = self.inner.sessions.lock().expect("Livecell sessions");
            targets
                .iter()
                .flat_map(|(session, pages)| pages.iter().map(move |page| (session, page)))
                .filter(|(session, page)| {
                    sessions
                        .get(*session)
                        .and_then(|state| state.pages.get(*page))
                        .is_some_and(|lease| {
                            !lease.is_live(
                                now,
                                self.inner.config.resume_ttl,
                                self.inner.config.connection_ttl,
                            )
                        })
                })
                .map(|(session, page)| (session.clone(), page.clone()))
                .collect()
        };
        if !stale.is_empty() {
            self.expire_candidates(stale, now).await;
        }
    }

    async fn expire_candidates(&self, candidates: Vec<(String, String)>, now: Instant) -> usize {
        let mut dropped = 0;
        for (session, page) in candidates {
            let state = self
                .inner
                .pages
                .lock()
                .expect("Livecell pages")
                .get(&page)
                .cloned();
            let Some(state) = state else {
                self.inner.expire_page_membership(&session, &page, now);
                continue;
            };
            let Ok(mut state) = state.try_lock() else {
                continue;
            };
            if state.retired || !self.inner.expire_page_membership(&session, &page, now) {
                continue;
            }
            if self.inner.forget_page(&page) {
                state.retired = true;
                dropped += 1;
                if let Err(error) = unwind::drop_component(state.component.as_mut()).await {
                    tracing::warn!(page = %page, error = %error, "Livecell component drop failed during expiry sweep");
                }
            }
        }
        dropped
    }
}
