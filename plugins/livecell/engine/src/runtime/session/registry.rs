use super::{NotificationLane, PushChannel, SessionState};
use crate::Viewer;
use std::collections::HashMap;
use std::sync::atomic::AtomicUsize;
use std::sync::Arc;
use std::time::Instant;

use super::super::{LivecellRuntime, RuntimeError, RuntimeInner};
use super::lease::PageLease;

/// 在 sessions 锁外调用：遵守 lane 先于 sessions 的锁序。
pub(in super::super) fn forget_visible_page(lane: &NotificationLane, page: &str) {
    for notification in lane
        .lock()
        .expect("Livecell session notifications")
        .iter_mut()
    {
        notification.visible_pages.remove(page);
    }
}

impl RuntimeInner {
    pub(in super::super) fn register_page(
        &self,
        requested: Option<&str>,
        page: &str,
        viewer: &Viewer,
        locale: &crate::Locale,
        replacing_page: Option<&str>,
    ) -> Result<(String, Arc<AtomicUsize>), RuntimeError> {
        let mut sessions = self.sessions.lock().expect("Livecell sessions");
        if let Some(session) = requested {
            let state = sessions
                .get_mut(session)
                .ok_or(RuntimeError::SessionNotFound)?;
            if &state.viewer != viewer {
                return Err(RuntimeError::Unauthorized);
            }
            if state.pages.len() >= self.config.max_pages_per_session
                && !replacing_page.is_some_and(|old| state.pages.contains_key(old))
            {
                return Err(RuntimeError::ResourceLimit {
                    resource: "recoverable pages per session",
                    limit: self.config.max_pages_per_session,
                });
            }
            // 导航与重挂产物接替同 session 的旧 page，浏览器已出示过凭据的事实随之继承。
            let claimed = replacing_page
                .and_then(|old| state.pages.get(old))
                .is_some_and(|lease| lease.claimed);
            let mut lease = PageLease::new(self.config.unconnected_idle_timeout, locale.clone());
            lease.claimed = claimed;
            state.pages.insert(page.to_string(), lease);
            return Ok((session.to_string(), Arc::clone(&state.queued_commands)));
        }
        if self.config.max_pages_per_session == 0 {
            return Err(RuntimeError::ResourceLimit {
                resource: "recoverable pages per session",
                limit: 0,
            });
        }
        let session = self.mint_session_token()?;
        let channel = PushChannel::new(self.config.notification_channel_capacity.max(1));
        let mut pages = HashMap::new();
        pages.insert(
            page.to_string(),
            PageLease::new(self.config.unconnected_idle_timeout, locale.clone()),
        );
        let queued_commands = Arc::new(AtomicUsize::new(0));
        let previous = sessions.insert(
            session.clone(),
            SessionState {
                viewer: viewer.clone(),
                pages,
                notifications: Default::default(),
                channel,
                queued_commands: Arc::clone(&queued_commands),
            },
        );
        if previous.is_some() {
            return Err(RuntimeError::TokenCollision);
        }
        Ok((session, queued_commands))
    }

    pub(in super::super) fn remove_page(&self, session: &str, page: &str) {
        let lane = {
            let mut sessions = self.sessions.lock().expect("Livecell sessions");
            let Some(state) = sessions.get_mut(session) else {
                return;
            };
            state.pages.remove(page);
            if state.pages.is_empty() {
                sessions.remove(session);
                return;
            }
            Arc::clone(&state.notifications)
        };
        forget_visible_page(&lane, page);
    }

    /// 调用方都已核对本页 connection 与 CSRF：HTTP-only 页面据此得到与 WS 连接相同的
    /// 恢复窗口，不按 `unconnected_idle_timeout` 过期。
    pub(in super::super) fn touch_page(
        &self,
        session: &str,
        page: &str,
    ) -> Result<(), RuntimeError> {
        let mut sessions = self.sessions.lock().expect("Livecell sessions");
        let lease = sessions
            .get_mut(session)
            .ok_or(RuntimeError::SessionNotFound)?
            .pages
            .get_mut(page)
            .ok_or(RuntimeError::PageNotFound)?;
        lease.last_seen = Instant::now();
        lease.claimed = true;
        Ok(())
    }
}

impl LivecellRuntime {
    pub(in super::super) async fn touch_retired_page(
        &self,
        page: &str,
        viewer: &Viewer,
    ) -> Result<(), RuntimeError> {
        let state = self
            .inner
            .pages
            .lock()
            .expect("Livecell pages")
            .get(page)
            .cloned()
            .ok_or(RuntimeError::PageNotFound)?;
        let state = self.lock_within_deadline(&state, page).await?;
        state.ensure_live()?;
        if &state.viewer != viewer {
            return Err(RuntimeError::Unauthorized);
        }
        self.inner.touch_page(&state.session, page)
    }
}
