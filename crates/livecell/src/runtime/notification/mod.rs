use super::delivery::EffectDelivery;
use super::session::{NotificationLane, PushChannel, SessionNotification};
use super::{opaque_token, LivecellRuntime, RuntimeError, RuntimeInner};
use crate::{
    live::NotificationDraft, AssetCollector, Assets, Effect, HtmlBuffer, NotificationRecord,
    RenderSink,
};
use std::collections::{HashSet, VecDeque};
use std::sync::Arc;
use std::time::Instant;

mod recipient;

type PagePush = (String, Arc<EffectDelivery>, usize);

impl RuntimeInner {
    /// sessions 锁内只取句柄，宿主 renderer 使用 lane 的不可变快照。
    pub(super) fn session_lane(
        &self,
        session: &str,
    ) -> Result<(NotificationLane, PushChannel), RuntimeError> {
        let sessions = self.sessions.read().unwrap_or_else(|e| e.into_inner());
        let state = sessions.get(session).ok_or(RuntimeError::SessionNotFound)?;
        Ok((Arc::clone(&state.mailbox), state.channel.clone()))
    }

    /// 已摘除的 page 不接收推送，取不到时按默认语言渲染。
    fn page_locale(&self, session: &str, page: &str) -> crate::Locale {
        let sessions = self.sessions.read().unwrap_or_else(|e| e.into_inner());
        sessions
            .get(session)
            .and_then(|state| state.pages.get(page))
            .map(|lease| lease.locale.clone())
            .unwrap_or_else(|| self.default_locale())
    }

    fn visible_pages(&self, session: &str) -> Result<HashSet<String>, RuntimeError> {
        let sessions = self.sessions.read().unwrap_or_else(|e| e.into_inner());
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
        F: Fn(&EffectDelivery) -> Result<(), RuntimeError>,
    {
        let records = self.notifications_from_drafts(drafts)?;
        let delivery = self.notification_transaction(session, |next| {
            for notification in &records {
                next.push_back(SessionNotification {
                    notification: notification.clone(),
                    visible_pages: [new_page.to_string()].into(),
                });
            }
            while next.len() > self.config.max_notifications_per_session {
                next.pop_front();
            }
            for notification in next.iter_mut() {
                notification.visible_pages.remove(old_page);
            }
            next.retain(|notification| !notification.visible_pages.is_empty());
            let delivery = self.notification_effect_from(next, new_page, locale)?;
            validate(&delivery)?;
            Ok((delivery, Vec::new()))
        })?;
        self.register_delivery(&delivery);
        Ok(delivery)
    }

    /// 组件事件与 `info` 产生的提示只挂在发起它的 page 上，同一 session 的其他标签页不显示。
    pub(super) fn record_notifications(
        &self,
        session: &str,
        page: &str,
        drafts: Vec<NotificationDraft>,
        effects: &mut Vec<Effect>,
        assets: &mut Assets,
    ) -> Result<(), RuntimeError> {
        if drafts.is_empty() {
            if !self
                .sessions
                .read()
                .unwrap_or_else(|e| e.into_inner())
                .contains_key(session)
            {
                return Err(RuntimeError::SessionNotFound);
            }
            return Ok(());
        }
        let records = self.notifications_from_drafts(drafts)?;
        let locale = self.page_locale(session, page);
        let current = self.notification_transaction(session, |next| {
            for notification in &records {
                next.push_back(SessionNotification {
                    notification: notification.clone(),
                    visible_pages: [page.to_string()].into(),
                });
            }
            while next.len() > self.config.max_notifications_per_session {
                next.pop_front();
            }
            let current = self.notification_effect_from(next, page, &locale)?;
            self.check_delivery(&current)?;
            Ok((current, Vec::new()))
        })?;
        assets.extend(&current.assets);
        effects.push(current.effect.clone());
        self.register_delivery(&current);
        Ok(())
    }

    fn notification_transaction<T>(
        &self,
        session: &str,
        prepare: impl Fn(&mut VecDeque<SessionNotification>) -> Result<(T, Vec<PagePush>), RuntimeError>,
    ) -> Result<T, RuntimeError> {
        let (lane, channel) = self.session_lane(session)?;
        loop {
            let snapshot = Arc::clone(&lane.lock().unwrap_or_else(|e| e.into_inner()));
            let mut next = (*snapshot).clone();
            let (result, pushes) = prepare(&mut next)?;
            let mut committed = lane.lock().unwrap_or_else(|e| e.into_inner());
            if !Arc::ptr_eq(&committed, &snapshot) {
                continue;
            }
            *committed = Arc::new(next);
            self.send_page_pushes(&channel, pushes);
            return Ok(result);
        }
    }

    fn page_pushes(
        &self,
        session: &str,
        mailbox: &VecDeque<SessionNotification>,
        pages: impl Iterator<Item = String>,
    ) -> Result<(Vec<PagePush>, Option<RuntimeError>), RuntimeError> {
        let mut pushes = Vec::new();
        let mut failure = None;
        for page in pages {
            match self.page_push(session, mailbox, &page) {
                Ok(push) => pushes.push(push),
                Err(error @ RuntimeError::Component(_)) => {
                    tracing::warn!(target: "kxed::livecell", page, error = %error, "livecell notification renderer failed for page");
                    failure = Some(error);
                }
                Err(error) => return Err(error),
            }
        }
        Ok((pushes, failure))
    }

    fn page_push(
        &self,
        session: &str,
        mailbox: &VecDeque<SessionNotification>,
        page: &str,
    ) -> Result<PagePush, RuntimeError> {
        let locale = self.page_locale(session, page);
        let delivery = self.notification_effect_from(mailbox, page, &locale)?;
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

    /// 宿主 renderer 在 lane 锁外运行，panic 按本页组件失败返回。
    pub(super) fn notification_effect_from(
        &self,
        mailbox: &VecDeque<SessionNotification>,
        page: &str,
        locale: &crate::Locale,
    ) -> Result<EffectDelivery, RuntimeError> {
        let records: Vec<_> = mailbox
            .iter()
            .filter(|notification| notification.visible_pages.contains(page))
            .map(|notification| notification.notification.clone())
            .collect();
        let renderer = self
            .notification_renderer
            .lock()
            .unwrap_or_else(|e| e.into_inner())
            .clone();
        let language = self.language(locale.clone());
        let (html, view_assets) = std::panic::catch_unwind(std::panic::AssertUnwindSafe(|| {
            let mut buf = HtmlBuffer::with_capacity(256);
            let mut assets = AssetCollector::new();
            buf.push_static("<div id=\"lc-livecell-notifications\" data-livecell-id=\"livecell-notifications\" aria-live=\"polite\">");
            {
                let mut sink = RenderSink::new(&mut buf, &mut assets);
                renderer.render_to(&records, &language, &mut sink);
            }
            buf.push_static("</div>");
            (buf.into_string(), assets.finish())
        }))
        .map_err(|_| {
            RuntimeError::Component(crate::LiveError::internal("notification renderer panicked"))
        })?;
        Ok(EffectDelivery {
            effect: Effect::Morph {
                target: "livecell-notifications".to_owned(),
                html,
            },
            assets: Assets::default(),
            view_assets,
        })
    }
}

impl LivecellRuntime {
    /// 把一条会话通知标为已读或关闭。N>1 下会话在别的进程时由宿主按 session token 单跳转交，结局见 LIVECELL 第 10 节：`OutcomeUnknown` 表示持有进程可能已经改动，不能当作没有执行。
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

    /// 持有进程执行宿主转交来的动作，不继续转交；应用写 [`LivecellRuntime::notification_action`]。
    #[doc(hidden)]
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
        let locale = self.inner.page_locale(session, page);
        let current = self.inner.notification_transaction(session, |next| {
            let notification = next
                .iter_mut()
                .find(|notification| notification.notification.id == id)
                .ok_or(RuntimeError::NotificationNotFound)?;
            if close {
                next.retain(|notification| notification.notification.id != id);
            } else {
                notification.notification.read = true;
            }
            let current = self.inner.notification_effect_from(next, page, &locale)?;
            self.inner.check_delivery(&current)?;
            let visible_pages = self.inner.visible_pages(session)?;
            let (pushes, _) = self.inner.page_pushes(
                session,
                next,
                visible_pages.into_iter().filter(|target| target != page),
            )?;
            Ok((current, pushes))
        })?;
        self.inner.register_delivery(&current);
        Ok(current)
    }
}
