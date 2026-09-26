use super::delivery::EffectDelivery;
use super::session::{SessionNotification, SessionPush, SessionState};
use super::{opaque_token, LivecellRuntime, RuntimeError, RuntimeInner};
use crate::{
    elements::{HtmlDiv, ToHtml},
    live::NotificationDraft,
    Assets, Effect, Notification,
};
use std::time::Instant;

impl RuntimeInner {
    pub(super) fn finalize_navigation_notifications<F>(
        &self,
        session: &str,
        old_page: &str,
        new_page: &str,
        drafts: Vec<NotificationDraft>,
        validate: F,
    ) -> Result<EffectDelivery, RuntimeError>
    where
        F: FnOnce(&EffectDelivery) -> Result<(), RuntimeError>,
    {
        let notifications = self.notifications_from_drafts(drafts)?;
        let added = !notifications.is_empty();
        let mut sessions = self.sessions.lock().expect("Livecell sessions");
        let state = sessions
            .get_mut(session)
            .ok_or(RuntimeError::SessionNotFound)?;
        let visible_pages = state.live_pages(
            Instant::now(),
            self.config.resume_ttl,
            self.config.connection_ttl,
        );
        let mut next = state.notifications.clone();
        for notification in notifications {
            next.push_back(SessionNotification {
                notification,
                visible_pages: visible_pages.clone(),
            });
        }
        while next.len() > self.config.max_notifications_per_session {
            next.pop_front();
        }
        for notification in &mut next {
            notification.visible_pages.remove(old_page);
        }
        next.retain(|notification| !notification.visible_pages.is_empty());
        let delivery = self.notification_effect_from(&next, new_page)?;
        validate(&delivery)?;
        let pushes = if added {
            visible_pages
                .iter()
                .filter(|target| target.as_str() != old_page && target.as_str() != new_page)
                .map(|target_page| {
                    let delivery = self.notification_effect_from(&next, target_page)?;
                    self.check_delivery(&delivery)?;
                    Ok((target_page.clone(), delivery))
                })
                .collect::<Result<Vec<_>, RuntimeError>>()?
        } else {
            Vec::new()
        };
        state.notifications = next;
        self.register_delivery(&delivery);
        for (target_page, delivery) in pushes {
            self.register_delivery(&delivery);
            let _ = state.sender.send(SessionPush {
                exclude_page: None,
                include_pages: Some([target_page].into()),
                delivery,
            });
        }
        Ok(delivery)
    }

    pub(super) fn record_notifications(
        &self,
        session: &str,
        page: &str,
        notifications: Vec<NotificationDraft>,
        effects: &mut Vec<Effect>,
        assets: &mut Assets,
    ) -> Result<(), RuntimeError> {
        let notifications = self.notifications_from_drafts(notifications)?;
        let mut sessions = self.sessions.lock().expect("Livecell sessions");
        let state = sessions
            .get_mut(session)
            .ok_or(RuntimeError::SessionNotFound)?;
        let visible_pages = state.live_pages(
            Instant::now(),
            self.config.resume_ttl,
            self.config.connection_ttl,
        );
        let added = !notifications.is_empty();
        let mut next = state.notifications.clone();
        for notification in notifications {
            next.push_back(SessionNotification {
                notification,
                visible_pages: visible_pages.clone(),
            });
        }
        if added {
            while next.len() > self.config.max_notifications_per_session {
                next.pop_front();
            }
            let current = self.notification_effect_from(&next, page)?;
            self.check_delivery(&current)?;
            let pushes = visible_pages
                .iter()
                .filter(|target| target.as_str() != page)
                .map(|target_page| {
                    let delivery = self.notification_effect_from(&next, target_page)?;
                    self.check_delivery(&delivery)?;
                    Ok((target_page.clone(), delivery))
                })
                .collect::<Result<Vec<_>, RuntimeError>>()?;
            state.notifications = next;
            assets.extend(&current.assets);
            effects.push(current.effect.clone());
            self.register_delivery(&current);
            for (target_page, delivery) in pushes {
                self.register_delivery(&delivery);
                let _ = state.sender.send(SessionPush {
                    exclude_page: None,
                    include_pages: Some([target_page].into()),
                    delivery,
                });
            }
        }
        Ok(())
    }

    fn notifications_from_drafts(
        &self,
        drafts: Vec<NotificationDraft>,
    ) -> Result<Vec<Notification>, RuntimeError> {
        drafts
            .into_iter()
            .map(|draft| {
                Ok(Notification {
                    id: opaque_token().map_err(|_| RuntimeError::Entropy)?,
                    level: draft.level,
                    message: draft.message,
                    read: false,
                })
            })
            .collect()
    }

    pub(super) fn notification_effect(
        &self,
        state: &SessionState,
        page: &str,
    ) -> Result<EffectDelivery, RuntimeError> {
        self.notification_effect_from(&state.notifications, page)
    }

    /// 调用方持有 sessions 锁：宿主 renderer 的 panic 若穿出这里会毒化该锁，
    /// 此后整个 runtime 的每个请求都在 `expect` 上 panic，所以就地截住并按组件失败返回。
    fn notification_effect_from(
        &self,
        notifications: &std::collections::VecDeque<SessionNotification>,
        page: &str,
    ) -> Result<EffectDelivery, RuntimeError> {
        let notifications: Vec<_> = notifications
            .iter()
            .filter(|notification| notification.visible_pages.contains(page))
            .map(|notification| notification.notification.clone())
            .collect();
        let renderer = self
            .notification_renderer
            .lock()
            .expect("Livecell notification renderer")
            .clone();
        let body = std::panic::catch_unwind(std::panic::AssertUnwindSafe(|| {
            renderer.render(&notifications)
        }))
        .map_err(|_| RuntimeError::Component("notification renderer panicked".to_string()))?;
        Ok(EffectDelivery::morph(
            "livecell-notifications",
            HtmlDiv::new()
                .id("lc-livecell-notifications")
                .data("livecell-id", "livecell-notifications")
                .aria("live", "polite")
                .child(body)
                .to_html(),
        ))
    }
}

impl LivecellRuntime {
    pub fn notify(
        &self,
        session: &str,
        level: impl Into<String>,
        message: impl Into<String>,
    ) -> Result<Notification, RuntimeError> {
        let mut sessions = self.inner.sessions.lock().expect("Livecell sessions");
        let state = sessions
            .get_mut(session)
            .ok_or(RuntimeError::SessionNotFound)?;
        let notification = Notification {
            id: opaque_token().map_err(|_| RuntimeError::Entropy)?,
            level: level.into(),
            message: message.into(),
            read: false,
        };
        let visible_pages = state.live_pages(
            Instant::now(),
            self.inner.config.resume_ttl,
            self.inner.config.connection_ttl,
        );
        let mut next = state.notifications.clone();
        next.push_back(SessionNotification {
            notification: notification.clone(),
            visible_pages: visible_pages.clone(),
        });
        while next.len() > self.inner.config.max_notifications_per_session {
            next.pop_front();
        }
        let pushes = visible_pages
            .iter()
            .map(|page| {
                let delivery = self.inner.notification_effect_from(&next, page)?;
                self.inner.check_delivery(&delivery)?;
                Ok((page.clone(), delivery))
            })
            .collect::<Result<Vec<_>, RuntimeError>>()?;
        state.notifications = next;
        for (page, delivery) in pushes {
            self.inner.register_delivery(&delivery);
            let _ = state.sender.send(SessionPush {
                exclude_page: None,
                include_pages: Some([page].into()),
                delivery,
            });
        }
        Ok(notification)
    }

    pub fn notification_action(
        &self,
        session: &str,
        page: &str,
        id: &str,
        close: bool,
    ) -> Result<Effect, RuntimeError> {
        Ok(self
            .notification_action_delivery(session, page, id, close)?
            .effect)
    }

    pub(super) fn notification_action_delivery(
        &self,
        session: &str,
        page: &str,
        id: &str,
        close: bool,
    ) -> Result<EffectDelivery, RuntimeError> {
        let mut sessions = self.inner.sessions.lock().expect("Livecell sessions");
        let state = sessions
            .get_mut(session)
            .ok_or(RuntimeError::SessionNotFound)?;
        let mut next = state.notifications.clone();
        let notification = next
            .iter_mut()
            .find(|notification| notification.notification.id == id)
            .ok_or(RuntimeError::NotificationNotFound)?;
        if close {
            next.retain(|notification| notification.notification.id != id);
        } else {
            notification.notification.read = true;
        }
        let current = self.inner.notification_effect_from(&next, page)?;
        self.inner.check_delivery(&current)?;
        let visible_pages = state.live_pages(
            Instant::now(),
            self.inner.config.resume_ttl,
            self.inner.config.connection_ttl,
        );
        let pushes = visible_pages
            .iter()
            .filter(|target| target.as_str() != page)
            .map(|target_page| {
                let delivery = self.inner.notification_effect_from(&next, target_page)?;
                self.inner.check_delivery(&delivery)?;
                Ok((target_page.clone(), delivery))
            })
            .collect::<Result<Vec<_>, RuntimeError>>()?;
        state.notifications = next;
        self.inner.register_delivery(&current);
        for (target_page, delivery) in pushes {
            self.inner.register_delivery(&delivery);
            let _ = state.sender.send(SessionPush {
                exclude_page: None,
                include_pages: Some([target_page].into()),
                delivery,
            });
        }
        Ok(current)
    }
}
