use super::delivery::EffectDelivery;
use super::lease::PageLease;
use super::{opaque_token, LivewireRuntime, RuntimeError, RuntimeInner};
use crate::{
    Assets, ClientKind, ClientMessage, Effect, Notification, ServerMessage, Viewer,
    PROTOCOL_VERSION,
};
use std::collections::{HashMap, HashSet, VecDeque};
use std::time::Instant;
use tokio::sync::broadcast;

pub(super) struct SessionState {
    pub(super) viewer: Viewer,
    pub(super) pages: HashMap<String, PageLease>,
    pub(super) notifications: VecDeque<SessionNotification>,
    pub(super) sender: broadcast::Sender<SessionPush>,
}

impl SessionState {
    pub(super) fn live_pages(&self, now: Instant, ttl: std::time::Duration) -> HashSet<String> {
        self.pages
            .iter()
            .filter(|(_, lease)| lease.is_live(now, ttl))
            .map(|(page, _)| page.clone())
            .collect()
    }
}

#[derive(Clone)]
pub(super) struct SessionNotification {
    pub(super) notification: Notification,
    pub(super) visible_pages: HashSet<String>,
}

#[derive(Clone, Debug)]
pub struct SessionPush {
    pub(super) exclude_page: Option<String>,
    pub(super) include_pages: Option<HashSet<String>>,
    pub(super) delivery: EffectDelivery,
}

impl SessionPush {
    pub fn applies_to(&self, page: &str) -> bool {
        self.exclude_page.as_deref() != Some(page)
            && self
                .include_pages
                .as_ref()
                .is_none_or(|pages| pages.contains(page))
    }

    pub fn effect(&self) -> Effect {
        self.delivery.effect.clone()
    }

    pub fn assets(&self) -> &Assets {
        &self.delivery.assets
    }
}

pub struct ConnectedPage {
    pub page: String,
    pub session: String,
    pub response: ServerMessage,
    pub receiver: broadcast::Receiver<SessionPush>,
}

impl Default for LivewireRuntime {
    fn default() -> Self {
        Self::from_validated_config(super::RuntimeConfig::default())
    }
}

impl RuntimeInner {
    pub(super) fn register_page(
        &self,
        requested: Option<&str>,
        page: &str,
        viewer: &Viewer,
        replacing_page: Option<&str>,
    ) -> Result<String, RuntimeError> {
        let mut sessions = self.sessions.lock().expect("Livewire sessions");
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
            state.pages.insert(
                page.to_string(),
                PageLease {
                    last_seen: Instant::now(),
                    active_connections: 0,
                },
            );
            return Ok(session.to_string());
        }
        if self.config.max_pages_per_session == 0 {
            return Err(RuntimeError::ResourceLimit {
                resource: "recoverable pages per session",
                limit: 0,
            });
        }
        let session = opaque_token().map_err(|_| RuntimeError::Entropy)?;
        let (sender, _) = broadcast::channel(self.config.notification_channel_capacity.max(1));
        let mut pages = HashMap::new();
        pages.insert(
            page.to_string(),
            PageLease {
                last_seen: Instant::now(),
                active_connections: 0,
            },
        );
        let previous = sessions.insert(
            session.clone(),
            SessionState {
                viewer: viewer.clone(),
                pages,
                notifications: VecDeque::new(),
                sender,
            },
        );
        if previous.is_some() {
            return Err(RuntimeError::TokenCollision);
        }
        Ok(session)
    }

    pub(super) fn remove_page(&self, session: &str, page: &str) {
        let mut sessions = self.sessions.lock().expect("Livewire sessions");
        let remove_session = if let Some(state) = sessions.get_mut(session) {
            state.pages.remove(page);
            for notification in &mut state.notifications {
                notification.visible_pages.remove(page);
            }
            state.pages.is_empty()
        } else {
            false
        };
        if remove_session {
            sessions.remove(session);
        }
    }

    pub(super) fn touch_page(&self, session: &str, page: &str) -> Result<(), RuntimeError> {
        let mut sessions = self.sessions.lock().expect("Livewire sessions");
        let lease = sessions
            .get_mut(session)
            .ok_or(RuntimeError::SessionNotFound)?
            .pages
            .get_mut(page)
            .ok_or(RuntimeError::PageNotFound)?;
        lease.last_seen = Instant::now();
        Ok(())
    }
}

impl LivewireRuntime {
    pub(super) async fn touch_retired_page(
        &self,
        page: &str,
        viewer: &Viewer,
    ) -> Result<(), RuntimeError> {
        let state = self
            .inner
            .pages
            .lock()
            .expect("Livewire pages")
            .get(page)
            .cloned()
            .ok_or(RuntimeError::PageNotFound)?;
        let state = state.lock().await;
        if &state.viewer != viewer {
            return Err(RuntimeError::Unauthorized);
        }
        self.inner.touch_page(&state.session, page)
    }

    pub async fn connect(
        &self,
        message: ClientMessage,
        viewer: &Viewer,
    ) -> Result<ConnectedPage, RuntimeError> {
        message
            .validate_with_limits(
                self.inner.config.max_request_bytes,
                self.inner.config.max_operations_per_message,
            )
            .map_err(|_| RuntimeError::InvalidMessage)?;
        self.sweep_expired().await;
        if message.kind != ClientKind::Connect {
            return Err(RuntimeError::ConnectRequired);
        }
        let page = self
            .inner
            .pages
            .lock()
            .expect("Livewire pages")
            .get(&message.page)
            .cloned()
            .ok_or(RuntimeError::PageNotFound)?;
        let page_state = page.lock().await;
        if page_state.connection != message.connection
            || page_state.csrf != message.csrf
            || &page_state.viewer != viewer
            || page_state.revision != message.revision
        {
            return Err(RuntimeError::Unauthorized);
        }
        let authorizer = self
            .inner
            .topic_authorizer
            .lock()
            .expect("Livewire topic authorizer")
            .clone();
        if page_state
            .topics
            .iter()
            .any(|topic| !authorizer.authorize(viewer, topic))
        {
            return Err(RuntimeError::Unauthorized);
        }
        let mut sessions = self.inner.sessions.lock().expect("Livewire sessions");
        let session = sessions
            .get_mut(&page_state.session)
            .ok_or(RuntimeError::SessionNotFound)?;
        let notification = if session
            .notifications
            .iter()
            .all(|notification| !notification.visible_pages.contains(&message.page))
        {
            None
        } else {
            Some(self.inner.notification_effect(session, &message.page))
        };
        let (effects, assets) = match &notification {
            Some(delivery) => (
                vec![delivery.effect.clone()],
                self.inner.check_delivery(delivery)?,
            ),
            None => (Vec::new(), Vec::new()),
        };
        let response = ServerMessage {
            version: PROTOCOL_VERSION,
            page: message.page.clone(),
            connection: None,
            csrf: None,
            event_id: Some(message.event_id),
            revision: page_state.revision,
            returns: Vec::new(),
            dispatches: Vec::new(),
            error: None,
            assets,
            effects,
        };
        self.inner.check_response(&response)?;
        if let Some(delivery) = &notification {
            self.inner.register_delivery(delivery);
        }
        let receiver = session.sender.subscribe();
        let lease = session
            .pages
            .get_mut(&message.page)
            .ok_or(RuntimeError::PageNotFound)?;
        lease.last_seen = Instant::now();
        lease.active_connections = lease.active_connections.saturating_add(1);
        Ok(ConnectedPage {
            page: message.page.clone(),
            session: page_state.session.clone(),
            response,
            receiver,
        })
    }

    pub fn disconnect(&self, session: &str, page: &str) {
        if let Some(state) = self
            .inner
            .sessions
            .lock()
            .expect("Livewire sessions")
            .get_mut(session)
        {
            if let Some(lease) = state.pages.get_mut(page) {
                lease.active_connections = lease.active_connections.saturating_sub(1);
                lease.last_seen = Instant::now();
            }
        }
    }

    pub fn transfer_connection(
        &self,
        session: &str,
        old_page: &str,
        new_page: &str,
    ) -> Result<(), RuntimeError> {
        if old_page == new_page {
            return Ok(());
        }
        let mut sessions = self.inner.sessions.lock().expect("Livewire sessions");
        let state = sessions
            .get_mut(session)
            .ok_or(RuntimeError::SessionNotFound)?;
        if let Some(old) = state.pages.get_mut(old_page) {
            old.active_connections = old.active_connections.saturating_sub(1);
            old.last_seen = Instant::now();
        }
        let new = state
            .pages
            .get_mut(new_page)
            .ok_or(RuntimeError::PageNotFound)?;
        new.active_connections = new.active_connections.saturating_add(1);
        new.last_seen = Instant::now();
        Ok(())
    }
}
