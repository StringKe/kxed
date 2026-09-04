use super::{LivewireRuntime, RuntimeError};
use crate::{ClientMessage, ServerMessage, Viewer};
use std::time::Instant;

pub(super) struct RetiredEvent {
    message: ClientMessage,
    viewer: Viewer,
    response: ServerMessage,
    completed_at: Instant,
}

impl LivewireRuntime {
    pub(super) fn retired_response(
        &self,
        message: &ClientMessage,
        viewer: &Viewer,
    ) -> Option<Result<ServerMessage, RuntimeError>> {
        let mut retired = self.inner.retired.lock().expect("Livewire retired events");
        retired.retain(|event| event.completed_at.elapsed() < self.inner.config.resume_ttl);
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
        let mut retired = self.inner.retired.lock().expect("Livewire retired events");
        retired.push_back(RetiredEvent {
            message,
            viewer,
            response,
            completed_at: Instant::now(),
        });
        while retired.len() > self.inner.config.max_retired_events {
            retired.pop_front();
        }
    }
}
