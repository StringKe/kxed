use super::{NotificationLane, PushChannel, SessionState};
use crate::sync::atomic::AtomicUsize;
use crate::Viewer;
use std::collections::HashMap;
use std::sync::Arc;
use std::time::Instant;

use super::super::{LivecellRuntime, RuntimeError, RuntimeInner};
use super::lease::PageLease;

pub(in super::super) const SESSION_PAGE_LIMIT_RESOURCE: &str = "recoverable pages per session";

/// 在 sessions 锁外调用：遵守 lane 先于 sessions 的锁序。
pub(in super::super) fn forget_visible_page(lane: &NotificationLane, page: &str) {
    let mut committed = lane.lock().unwrap_or_else(|e| e.into_inner());
    for notification in Arc::make_mut(&mut committed).iter_mut() {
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
        let mut sessions = self.sessions.write().unwrap_or_else(|e| e.into_inner());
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
                    resource: SESSION_PAGE_LIMIT_RESOURCE,
                    limit: self.config.max_pages_per_session,
                });
            }
            // 导航与重挂产物接替同 session 的被替换 page，浏览器已出示过凭据的事实随之继承。
            let claimed = replacing_page
                .and_then(|old| state.pages.get(old))
                .is_some_and(PageLease::is_claimed);
            let lease = PageLease::new(self.config.unconnected_idle_timeout, locale.clone());
            lease.set_claimed(claimed);
            state.pages.insert(page.to_string(), lease);
            return Ok((session.to_string(), Arc::clone(&state.queued_commands)));
        }
        if self.config.max_pages_per_session == 0 {
            return Err(RuntimeError::ResourceLimit {
                resource: SESSION_PAGE_LIMIT_RESOURCE,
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
                mailbox: Default::default(),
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
            let mut sessions = self.sessions.write().unwrap_or_else(|e| e.into_inner());
            let Some(state) = sessions.get_mut(session) else {
                return;
            };
            state.pages.remove(page);
            if state.pages.is_empty() {
                sessions.remove(session);
                return;
            }
            Arc::clone(&state.mailbox)
        };
        forget_visible_page(&lane, page);
    }

    pub(in super::super) fn prune_empty_session(&self, session: &str) {
        let mut sessions = self.sessions.write().unwrap_or_else(|e| e.into_inner());
        if sessions
            .get(session)
            .is_some_and(|state| state.pages.is_empty())
        {
            sessions.remove(session);
        }
    }

    pub(in super::super) fn should_evict_for_session_limit(
        error: &super::super::MountError,
    ) -> bool {
        matches!(
            error,
            super::super::MountError::ResourceLimit { resource, .. }
                if *resource == SESSION_PAGE_LIMIT_RESOURCE
        )
    }

    pub(in super::super) fn map_register_error(error: RuntimeError) -> super::super::MountError {
        match error {
            RuntimeError::Unauthorized => super::super::MountError::SessionUnauthorized,
            RuntimeError::Addressing => super::super::MountError::Addressing,
            RuntimeError::ResourceLimit { resource, limit } => {
                super::super::MountError::ResourceLimit { resource, limit }
            }
            _ => super::super::MountError::SessionUnavailable,
        }
    }

    /// 调用方都已核对本页 connection 与 CSRF：HTTP-only 页面据此得到与 WS 连接相同的恢复窗口，不按 `unconnected_idle_timeout` 过期。
    pub(in super::super) fn touch_page(
        &self,
        session: &str,
        page: &str,
    ) -> Result<(), RuntimeError> {
        let sessions = self.sessions.read().unwrap_or_else(|e| e.into_inner());
        let lease = sessions
            .get(session)
            .ok_or(RuntimeError::SessionNotFound)?
            .pages
            .get(page)
            .ok_or(RuntimeError::PageNotFound)?;
        lease.touch_page(Instant::now());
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
            .read()
            .unwrap_or_else(|e| e.into_inner())
            .get(page)
            .cloned()
            .ok_or(RuntimeError::PageNotFound)?;
        let state = self.lock_bounded(&state, page).await?;
        state.ensure_live()?;
        if &state.viewer != viewer {
            return Err(RuntimeError::Unauthorized);
        }
        self.inner.touch_page(&state.session, page)
    }
}
