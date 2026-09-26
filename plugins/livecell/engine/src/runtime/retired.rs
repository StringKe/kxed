use super::{LivecellRuntime, RuntimeError};
use crate::{ClientMessage, ServerMessage, Viewer};
use std::time::Instant;

pub(super) struct RetiredEvent {
    message: ClientMessage,
    viewer: Viewer,
    response: ServerMessage,
    completed_at: Instant,
}

impl LivecellRuntime {
    pub(super) fn retired_response(
        &self,
        message: &ClientMessage,
        viewer: &Viewer,
    ) -> Option<Result<ServerMessage, RuntimeError>> {
        let mut retired = self.inner.retired.lock().expect("Livecell retired events");
        retired.expire_while(|event| event.completed_at.elapsed() >= self.inner.config.resume_ttl);
        let event = retired.iter().find(|event| {
            event.message.page == message.page && event.message.event_id == message.event_id
        })?;
        if event.viewer != *viewer
            || event.message.connection != message.connection
            || event.message.csrf != message.csrf
        {
            return Some(Err(RuntimeError::Unauthorized));
        }
        if event.message != *message {
            return Some(Err(RuntimeError::EventIdConflict));
        }
        Some(Ok(event.response.clone()))
    }

    pub(super) fn remember_retired(
        &self,
        message: ClientMessage,
        viewer: Viewer,
        response: ServerMessage,
    ) {
        let bytes = crate::store::json_len(&message) + crate::store::json_len(&response);
        let mut retired = self.inner.retired.lock().expect("Livecell retired events");
        retired.push(
            RetiredEvent {
                message,
                viewer,
                response,
                completed_at: Instant::now(),
            },
            bytes,
            self.inner.config.max_retired_events,
            self.inner.config.max_replay_bytes,
        );
    }
}
