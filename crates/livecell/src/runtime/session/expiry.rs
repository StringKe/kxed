use super::registry::forget_visible_page;
use crate::runtime::retiring::Tombstone;
use crate::runtime::{LivecellRuntime, RuntimeInner};
use std::time::Instant;

impl RuntimeInner {
    fn expired_page_candidates(&self, now: Instant) -> Vec<(String, String)> {
        self.sessions
            .read()
            .unwrap_or_else(|e| e.into_inner())
            .iter()
            .flat_map(|(session, state)| {
                state
                    .pages
                    .iter()
                    .filter(|(_, lease)| {
                        !lease.is_live(
                            now,
                            self.config.resume_idle_timeout,
                            self.config.connection_idle_timeout,
                        )
                    })
                    .map(|(page, _)| (session.clone(), page.clone()))
                    .collect::<Vec<_>>()
            })
            .collect()
    }

    fn is_page_expired(&self, session: &str, page: &str, now: Instant) -> bool {
        self.sessions
            .read()
            .unwrap_or_else(|e| e.into_inner())
            .get(session)
            .and_then(|state| state.pages.get(page))
            .is_some_and(|lease| {
                !lease.is_live(
                    now,
                    self.config.resume_idle_timeout,
                    self.config.connection_idle_timeout,
                )
            })
    }

    fn expire_page_membership(&self, session: &str, page: &str, now: Instant) -> bool {
        let lane = {
            let mut sessions = self.sessions.write().unwrap_or_else(|e| e.into_inner());
            let expired = sessions
                .get(session)
                .and_then(|state| state.pages.get(page))
                .is_some_and(|lease| {
                    !lease.is_live(
                        now,
                        self.config.resume_idle_timeout,
                        self.config.connection_idle_timeout,
                    )
                });
            if !expired {
                return false;
            }
            let state = sessions.get_mut(session).expect("checked Livecell session");
            state.pages.remove(page);
            if state.pages.is_empty() {
                sessions.remove(session);
                return true;
            }
            std::sync::Arc::clone(&state.mailbox)
        };
        forget_visible_page(&lane, page);
        true
    }

    /// 摘除在持页锁时同步完成，组件换成占位后进释放队列：调用方在这之后被取消，page 也不会停在已摘除却未释放的半途状态。
    fn expire_candidates(&self, candidates: Vec<(String, String)>, now: Instant) -> usize {
        let mut dropped = 0;
        for (session, page) in candidates {
            let state = self
                .pages
                .read()
                .unwrap_or_else(|e| e.into_inner())
                .get(&page)
                .cloned();
            let Some(state) = state else {
                self.expire_page_membership(&session, &page, now);
                continue;
            };
            let Ok(mut state) = state.try_lock() else {
                continue;
            };
            if state.retired || !self.expire_page_membership(&session, &page, now) {
                continue;
            }
            if self.forget_page(&page) {
                state.retired = true;
                state.loads.abort();
                dropped += 1;
                let component = std::mem::replace(&mut state.component, Tombstone::boxed());
                self.queue_retiring(page, component);
            }
        }
        dropped
    }

    fn session_eviction_candidates(&self, session: &str, now: Instant) -> Vec<String> {
        let mut candidates: Vec<(u8, Instant, String)> = self
            .sessions
            .read()
            .unwrap_or_else(|e| e.into_inner())
            .get(session)
            .map(|state| {
                state
                    .pages
                    .iter()
                    .filter(|(_, lease)| {
                        !lease.is_connection_active(now, self.config.connection_idle_timeout)
                    })
                    .map(|(page, lease)| {
                        let tier = if !lease.is_live(
                            now,
                            self.config.resume_idle_timeout,
                            self.config.connection_idle_timeout,
                        ) {
                            0
                        } else if !lease.is_claimed() {
                            1
                        } else {
                            2
                        };
                        (tier, lease.last_seen(), page.clone())
                    })
                    .collect()
            })
            .unwrap_or_default();
        candidates.sort_unstable_by(|a, b| a.0.cmp(&b.0).then_with(|| a.1.cmp(&b.1)));
        candidates.into_iter().map(|(_, _, page)| page).collect()
    }

    fn evict_idle_membership(&self, session: &str, page: &str, now: Instant) -> bool {
        let lane = {
            let mut sessions = self.sessions.write().unwrap_or_else(|e| e.into_inner());
            let Some(state) = sessions.get_mut(session) else {
                return false;
            };
            let evictable = state.pages.get(page).is_some_and(|lease| {
                !lease.is_connection_active(now, self.config.connection_idle_timeout)
            });
            if !evictable {
                return false;
            }
            state.pages.remove(page);
            std::sync::Arc::clone(&state.mailbox)
        };
        forget_visible_page(&lane, page);
        true
    }
}

impl LivecellRuntime {
    /// 宿主按 `sweep_interval` 周期调用：全量摘除过期 page，并执行排队中的组件释放。
    /// 满载 mount 的全量摘除、connect 与命令前对所涉 page 的复核、topic push 前对订阅 page 的复核都只做同步摘除，`drop_component` 统一留给这里与 shutdown。
    pub async fn sweep_expired(&self) -> usize {
        let expired = self.expire_idle_pages();
        self.drop_retiring().await;
        expired
    }

    pub(in crate::runtime) fn expire_idle_pages(&self) -> usize {
        let now = Instant::now();
        let candidates = self.inner.expired_page_candidates(now);
        self.inner.expire_candidates(candidates, now)
    }

    /// 同一 session 达到 `max_pages_per_session` 时，按「已过期 -> 未连接未认领最老 -> 已断开最老」顺序淘汰一页空闲 page；
    /// 正在活跃连接中的 page 绝不淘汰。调用时不得持有 `pages` 或 `sessions` 锁。
    pub(in crate::runtime) fn evict_session_idle_page(&self, session: &str) -> bool {
        let now = Instant::now();
        for page in self.inner.session_eviction_candidates(session, now) {
            let cell = self
                .inner
                .pages
                .read()
                .unwrap_or_else(|e| e.into_inner())
                .get(&page)
                .cloned();
            let Some(cell) = cell else {
                if self.inner.evict_idle_membership(session, &page, now) {
                    return true;
                }
                continue;
            };
            let Ok(mut state) = cell.try_lock() else {
                continue;
            };
            if state.retired || !self.inner.evict_idle_membership(session, &page, now) {
                continue;
            }
            if self.inner.forget_page(&page) {
                state.retired = true;
                state.loads.abort();
                let component = std::mem::replace(&mut state.component, Tombstone::boxed());
                self.inner.queue_retiring(page, component);
            }
            return true;
        }
        false
    }

    pub(in crate::runtime) fn expire_page_if_stale(&self, page: &str) {
        let cell = self
            .inner
            .pages
            .read()
            .unwrap_or_else(|e| e.into_inner())
            .get(page)
            .cloned();
        let Some(cell) = cell else {
            return;
        };
        let _ = self.expire_cell_if_stale(page, &cell);
    }

    /// 检查给定 `PageCell` 是否已过期；热路径仅持 `sessions` 读锁校验，未过期时零分配返回 `false`。
    pub(in crate::runtime) fn expire_cell_if_stale(
        &self,
        page: &str,
        cell: &crate::runtime::PageCell,
    ) -> bool {
        let now = Instant::now();
        let session = cell.session();
        if !self.inner.is_page_expired(session, page, now) {
            return false;
        }
        let Ok(mut state) = cell.try_lock() else {
            return false;
        };
        if state.retired || !self.inner.expire_page_membership(session, page, now) {
            return false;
        }
        if self.inner.forget_page(page) {
            state.retired = true;
            state.loads.abort();
            let component = std::mem::replace(&mut state.component, Tombstone::boxed());
            self.inner.queue_retiring(page.to_string(), component);
        }
        true
    }

    pub(in crate::runtime) fn expire_stale_subscribers(
        &self,
        targets: &std::collections::HashMap<String, std::collections::HashSet<String>>,
    ) {
        let now = Instant::now();
        let stale: Vec<(String, String)> = {
            let sessions = self
                .inner
                .sessions
                .read()
                .unwrap_or_else(|e| e.into_inner());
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
                                self.inner.config.resume_idle_timeout,
                                self.inner.config.connection_idle_timeout,
                            )
                        })
                })
                .map(|(session, page)| (session.clone(), page.clone()))
                .collect()
        };
        if !stale.is_empty() {
            self.inner.expire_candidates(stale, now);
        }
    }
}
