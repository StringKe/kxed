use crate::runtime::{LivecellRuntime, RuntimeInner};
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
    pub async fn sweep_expired(&self) -> usize {
        let now = Instant::now();
        let candidates = self.inner.expired_page_candidates(now);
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
                if let Err(error) = state.component.drop_component().await {
                    tracing::warn!(page = %page, error = %error, "Livecell component drop failed during expiry sweep");
                }
            }
        }
        dropped
    }
}
