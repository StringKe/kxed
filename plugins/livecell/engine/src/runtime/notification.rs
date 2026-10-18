use super::delivery::EffectDelivery;
use super::session::{NotificationLane, PushChannel, SessionNotification};
use super::{opaque_token, LivecellRuntime, RuntimeError, RuntimeInner};
use crate::{
    elements::{HtmlDiv, ToHtml},
    live::NotificationDraft,
    Assets, Effect, NotificationRecord,
};
use std::collections::{HashSet, VecDeque};
use std::sync::Arc;
use std::time::Instant;

type PagePush = (String, Arc<EffectDelivery>, usize);

impl RuntimeInner {
    /// sessions 锁内只取句柄，宿主 renderer 在 lane 锁内运行，不阻塞其他 session 的 connect 与推送。
    pub(super) fn session_lane(
        &self,
        session: &str,
    ) -> Result<(NotificationLane, PushChannel), RuntimeError> {
        let sessions = self.sessions.lock().expect("Livecell sessions");
        let state = sessions.get(session).ok_or(RuntimeError::SessionNotFound)?;
        Ok((Arc::clone(&state.notifications), state.channel.clone()))
    }

    /// 已摘除的 page 不再接收推送，取不到时按默认语言渲染。
    fn page_locale(&self, session: &str, page: &str) -> crate::Locale {
        let sessions = self.sessions.lock().expect("Livecell sessions");
        sessions
            .get(session)
            .and_then(|state| state.pages.get(page))
            .map(|lease| lease.locale.clone())
            .unwrap_or_else(|| self.default_locale())
    }

    fn visible_pages(&self, session: &str) -> Result<HashSet<String>, RuntimeError> {
        let sessions = self.sessions.lock().expect("Livecell sessions");
        let state = sessions.get(session).ok_or(RuntimeError::SessionNotFound)?;
        Ok(state.live_pages(
            Instant::now(),
            self.config.resume_idle_timeout,
            self.config.connection_idle_timeout,
        ))
    }

    pub(super) fn finalize_navigation_notifications<F>(
        &self,
        session: &str,
        old_page: &str,
        new_page: &str,
        locale: &crate::Locale,
        drafts: Vec<NotificationDraft>,
        validate: F,
    ) -> Result<EffectDelivery, RuntimeError>
    where
        F: FnOnce(&EffectDelivery) -> Result<(), RuntimeError>,
    {
        let notifications = self.notifications_from_drafts(drafts)?;
        let added = !notifications.is_empty();
        let (lane, channel) = self.session_lane(session)?;
        let mut committed = lane.lock().expect("Livecell session notifications");
        let visible_pages = self.visible_pages(session)?;
        let mut next = committed.clone();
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
        let delivery = self.notification_effect_from(&next, new_page, locale)?;
        validate(&delivery)?;
        let pushes = if added {
            visible_pages
                .iter()
                .filter(|target| target.as_str() != old_page && target.as_str() != new_page)
                .map(|target_page| self.page_push(session, &next, target_page))
                .collect::<Result<Vec<_>, RuntimeError>>()?
        } else {
            Vec::new()
        };
        *committed = next;
        self.register_delivery(&delivery);
        self.send_page_pushes(&channel, pushes);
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
        let (lane, channel) = self.session_lane(session)?;
        if notifications.is_empty() {
            return Ok(());
        }
        let mut committed = lane.lock().expect("Livecell session notifications");
        let visible_pages = self.visible_pages(session)?;
        let mut next = committed.clone();
        for notification in notifications {
            next.push_back(SessionNotification {
                notification,
                visible_pages: visible_pages.clone(),
            });
        }
        while next.len() > self.config.max_notifications_per_session {
            next.pop_front();
        }
        let locale = self.page_locale(session, page);
        let current = self.notification_effect_from(&next, page, &locale)?;
        self.check_delivery(&current)?;
        let pushes = visible_pages
            .iter()
            .filter(|target| target.as_str() != page)
            .map(|target_page| self.page_push(session, &next, target_page))
            .collect::<Result<Vec<_>, RuntimeError>>()?;
        *committed = next;
        assets.extend(&current.assets);
        effects.push(current.effect.clone());
        self.register_delivery(&current);
        self.send_page_pushes(&channel, pushes);
        Ok(())
    }

    fn page_push(
        &self,
        session: &str,
        notifications: &VecDeque<SessionNotification>,
        page: &str,
    ) -> Result<PagePush, RuntimeError> {
        let locale = self.page_locale(session, page);
        let delivery = self.notification_effect_from(notifications, page, &locale)?;
        let bytes = self.delivery_bytes(&delivery)?;
        Ok((page.to_string(), Arc::new(delivery), bytes))
    }

    fn send_page_pushes(&self, channel: &PushChannel, pushes: Vec<PagePush>) {
        for (page, delivery, bytes) in pushes {
            self.register_delivery(&delivery);
            channel.send_push(self, [page].into(), delivery, bytes);
        }
    }

    fn notifications_from_drafts(
        &self,
        drafts: Vec<NotificationDraft>,
    ) -> Result<Vec<NotificationRecord>, RuntimeError> {
        drafts
            .into_iter()
            .map(|draft| {
                Ok(NotificationRecord {
                    id: opaque_token().map_err(|_| RuntimeError::Entropy)?,
                    level: draft.level,
                    message: draft.message,
                    read: false,
                })
            })
            .collect()
    }

    /// 调用方持有该 session 的 lane 锁：宿主 renderer 的 panic 若穿出这里会毒化该锁，
    /// 此后这个 session 的每个请求都在 `expect` 上 panic，所以就地截住并按组件失败返回。
    pub(super) fn notification_effect_from(
        &self,
        notifications: &VecDeque<SessionNotification>,
        page: &str,
        locale: &crate::Locale,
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
        let language = self.language(locale.clone());
        let body = std::panic::catch_unwind(std::panic::AssertUnwindSafe(|| {
            renderer.render(&notifications, &language)
        }))
        .map_err(|_| {
            RuntimeError::Component(crate::LiveError::internal("notification renderer panicked"))
        })?;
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
    /// 在事件之外给一个会话发通知，推给该会话全部在线 page。N>1 下会话在别的进程时由宿主单跳转交，
    /// 结局见 LIVECELL 第 10 节：`OutcomeUnknown` 表示持有进程可能已经写入，重发会多出一条。
    pub async fn notify(
        &self,
        session: &str,
        level: impl Into<String>,
        message: impl Into<String>,
    ) -> Result<NotificationRecord, RuntimeError> {
        let (level, message) = (level.into(), message.into());
        let relayed = self
            .inner
            .session_relay()
            .and_then(|relay| relay.notify(session, &level, &message));
        match relayed {
            Some(relayed) => relayed.await,
            None => self.notify_local(session, level, message),
        }
    }

    /// 把一条会话通知标为已读或关闭，路由同 [`LivecellRuntime::notify`]。
    pub async fn notification_action(
        &self,
        session: &str,
        page: &str,
        id: &str,
        close: bool,
    ) -> Result<Effect, RuntimeError> {
        let relayed = self
            .inner
            .session_relay()
            .and_then(|relay| relay.notification_action(session, page, id, close));
        match relayed {
            Some(relayed) => relayed.await,
            None => self.notification_action_local(session, page, id, close),
        }
    }

    /// 只到本进程持有的会话，不经宿主转交。持有进程执行转交来的操作时用它，应用写 [`LivecellRuntime::notify`]。
    pub fn notify_local(
        &self,
        session: &str,
        level: impl Into<String>,
        message: impl Into<String>,
    ) -> Result<NotificationRecord, RuntimeError> {
        let (lane, channel) = self.inner.session_lane(session)?;
        let notification = NotificationRecord {
            id: opaque_token().map_err(|_| RuntimeError::Entropy)?,
            level: level.into(),
            message: message.into(),
            read: false,
        };
        let mut committed = lane.lock().expect("Livecell session notifications");
        let visible_pages = self.inner.visible_pages(session)?;
        let mut next = committed.clone();
        next.push_back(SessionNotification {
            notification: notification.clone(),
            visible_pages: visible_pages.clone(),
        });
        while next.len() > self.inner.config.max_notifications_per_session {
            next.pop_front();
        }
        let pushes = visible_pages
            .iter()
            .map(|page| self.inner.page_push(session, &next, page))
            .collect::<Result<Vec<_>, RuntimeError>>()?;
        *committed = next;
        self.inner.send_page_pushes(&channel, pushes);
        Ok(notification)
    }

    /// [`LivecellRuntime::notification_action`] 的本进程版本，用途同 [`LivecellRuntime::notify_local`]。
    pub fn notification_action_local(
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
        let (lane, channel) = self.inner.session_lane(session)?;
        let mut committed = lane.lock().expect("Livecell session notifications");
        let mut next = committed.clone();
        let notification = next
            .iter_mut()
            .find(|notification| notification.notification.id == id)
            .ok_or(RuntimeError::NotificationNotFound)?;
        if close {
            next.retain(|notification| notification.notification.id != id);
        } else {
            notification.notification.read = true;
        }
        let locale = self.inner.page_locale(session, page);
        let current = self.inner.notification_effect_from(&next, page, &locale)?;
        self.inner.check_delivery(&current)?;
        let visible_pages = self.inner.visible_pages(session)?;
        let pushes = visible_pages
            .iter()
            .filter(|target| target.as_str() != page)
            .map(|target_page| self.inner.page_push(session, &next, target_page))
            .collect::<Result<Vec<_>, RuntimeError>>()?;
        *committed = next;
        self.inner.register_delivery(&current);
        self.inner.send_page_pushes(&channel, pushes);
        Ok(current)
    }
}
