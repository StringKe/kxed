mod event;
mod query;

use super::*;
use crate::{ClientMessage, PROTOCOL_VERSION};

impl LivecellRuntime {
    pub async fn handle(
        &self,
        message: ClientMessage,
        viewer: &Viewer,
    ) -> Result<ServerMessage, RuntimeError> {
        message
            .validate_with_limits(
                self.inner.config.max_request_bytes,
                self.inner.config.max_operations_per_message,
            )
            .map_err(|_| RuntimeError::InvalidMessage)?;
        self.sweep_expired().await;
        if let Some(response) = self.retired_response(&message, viewer) {
            let response = response?;
            if response.page != message.page {
                self.touch_retired_page(&response.page, viewer).await?;
            }
            return Ok(response);
        }
        let page = self
            .inner
            .pages
            .lock()
            .expect("Livecell pages")
            .get(&message.page)
            .cloned()
            .ok_or(RuntimeError::PageNotFound)?;
        let mut state = page.lock().await;
        if state.connection != message.connection
            || state.csrf != message.csrf
            || &state.viewer != viewer
        {
            return Err(RuntimeError::Unauthorized);
        }
        if message.kind == ClientKind::Query
            && !state
                .component
                .authorize_query(viewer)
                .await
                .map_err(RuntimeError::Component)?
        {
            return Err(RuntimeError::Forbidden);
        }
        if let Some(processed) = state
            .processed
            .iter()
            .find(|processed| processed.event_id == message.event_id)
        {
            if processed.revision == message.revision
                && processed.kind == message.kind
                && processed.target == message.target
                && processed.payload == message.payload
                && processed.updates == message.updates
                && processed.calls == message.calls
            {
                self.inner.touch_page(&state.session, &message.page)?;
                return Ok(processed.outcome.clone());
            }
            return Err(RuntimeError::EventIdConflict);
        }
        if state.revision != message.revision {
            return Err(RuntimeError::Revision {
                expected: state.revision,
                actual: message.revision,
            });
        }
        self.inner.touch_page(&state.session, &message.page)?;
        if message.kind == ClientKind::Navigate {
            let old_page = message.page.clone();
            let viewer = state.viewer.clone();
            let session = state.session.clone();
            let revision = state.revision;
            drop(state);
            let Some(response) = self
                .navigate(
                    old_page,
                    message.event_id.clone(),
                    message.target.clone(),
                    viewer.clone(),
                    session,
                )
                .await?
            else {
                return self.reload_response(
                    &message.page,
                    &message.event_id,
                    revision,
                    &message.target,
                );
            };
            self.remember_retired(message, viewer, response.clone());
            return Ok(response);
        }
        if message.kind == ClientKind::Drop {
            let response = ServerMessage {
                version: PROTOCOL_VERSION,
                page: message.page.clone(),
                connection: None,
                csrf: None,
                event_id: Some(message.event_id.clone()),
                revision: state.revision,
                returns: Vec::new(),
                dispatches: Vec::new(),
                error: None,
                assets: Vec::new(),
                effects: Vec::new(),
            };
            drop(state);
            self.drop_page(&message.page).await?;
            self.remember_retired(message, viewer.clone(), response.clone());
            return Ok(response);
        }
        if message.kind == ClientKind::Query {
            return self.handle_query(message, state, viewer).await;
        }
        if message.kind == ClientKind::Event {
            return self.handle_event(message, state, viewer).await;
        }
        Err(RuntimeError::UnsupportedKind)
    }
}

pub(super) fn remember_processed(
    state: &mut PageState,
    message: ClientMessage,
    response: ServerMessage,
    limit: usize,
) {
    state.processed.push_back(ProcessedOutcome {
        event_id: message.event_id,
        revision: message.revision,
        kind: message.kind,
        target: message.target,
        payload: message.payload,
        updates: message.updates,
        calls: message.calls,
        outcome: response,
    });
    while state.processed.len() > limit {
        state.processed.pop_front();
    }
}
