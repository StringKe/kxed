use super::{LivecellRuntime, PageState, ProcessedOutcome, RuntimeError};
use crate::{ClientMessage, ServerMessage, Viewer};
use std::time::Instant;

/// 已退役 page 的命令结果。普通事件只在 page 退役时从 page 自己的去重环迁入，
/// 全进程共享的这只环因此不会被其他用户的日常事件流量挤掉。
pub(super) struct RetiredEvent {
    page: String,
    connection: String,
    csrf: String,
    viewer: Viewer,
    processed: ProcessedOutcome,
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
            event.page == message.page && event.processed.event_id == message.event_id
        })?;
        if event.viewer != *viewer
            || event.connection != message.connection
            || event.csrf != message.csrf
        {
            return Some(Err(RuntimeError::Unauthorized));
        }
        if !event.processed.matches(message) {
            return Some(Err(RuntimeError::EventIdConflict));
        }
        Some(Ok(event.processed.outcome.clone()))
    }

    /// 退役 page 的命令自身：Navigate、Drop 与事件内导航的结果在 page 摘除后仍要可重放。
    pub(super) fn remember_retired(
        &self,
        message: ClientMessage,
        viewer: Viewer,
        response: ServerMessage,
    ) {
        let bytes = crate::store::json_len(&message) + crate::store::json_len(&response);
        let event = RetiredEvent {
            page: message.page.clone(),
            connection: message.connection.clone(),
            csrf: message.csrf.clone(),
            viewer,
            processed: ProcessedOutcome::from_message(message, response),
            completed_at: Instant::now(),
        };
        self.push_retired(event, bytes);
    }

    /// page 摘除时把它去重环里已完成的事件迁入 retired，超时重放仍能拿回原结果。
    pub(super) fn retire_processed(&self, page: &str, state: &mut PageState) {
        let completed_at = Instant::now();
        for (bytes, processed) in state.processed.drain() {
            let event = RetiredEvent {
                page: page.to_string(),
                connection: state.connection.clone(),
                csrf: state.csrf.clone(),
                viewer: state.viewer.clone(),
                processed,
                completed_at,
            };
            self.push_retired(event, bytes);
        }
    }

    fn push_retired(&self, event: RetiredEvent, bytes: usize) {
        self.inner
            .retired
            .lock()
            .expect("Livecell retired events")
            .push(
                event,
                bytes,
                self.inner.config.max_retired_events,
                self.inner.config.max_replay_bytes,
            );
    }
}
