use super::{LivecellRuntime, PageState, ProcessedOutcome, RuntimeError};
use crate::{ClientMessage, DecodedMessage, ServerMessage, Viewer};
use std::sync::atomic::Ordering;
use std::sync::Arc;
use std::time::Instant;

/// 已退役 page 的命令结果。普通事件只在 page 退役时迁入最新一条，全进程共享的这只环因此不会被其他用户的日常事件与导航流量挤掉。
pub(super) struct RetiredEvent {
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
    ) -> Option<Result<Arc<ServerMessage>, RuntimeError>> {
        if !self.inner.has_retired.load(Ordering::Acquire) {
            return None;
        }
        let mut retired = self.inner.retired.lock().unwrap_or_else(|e| e.into_inner());
        retired.expire_while(|event| {
            event.completed_at.elapsed() >= self.inner.config.resume_idle_timeout
        });
        if retired.is_empty() {
            self.inner.has_retired.store(false, Ordering::Release);
            return None;
        }
        let event = retired.get(&(message.page.clone(), message.event_id.clone()))?;
        if !super::credentials::credentials_match(
            &event.connection,
            &event.csrf,
            &message.connection,
            &message.csrf,
        ) || event.viewer != *viewer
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
        message: DecodedMessage,
        viewer: Viewer,
        response: ServerMessage,
    ) -> Arc<ServerMessage> {
        let bytes = message.bytes() + crate::store::json_len(&response);
        let message = message.into_message();
        let key = (message.page.clone(), message.event_id.clone());
        let response = Arc::new(response);
        let event = RetiredEvent {
            connection: message.connection.clone(),
            csrf: message.csrf.clone(),
            viewer,
            processed: ProcessedOutcome::from_message(message, response.clone()),
            completed_at: Instant::now(),
        };
        self.push_retired(key, event, bytes);
        response
    }

    /// page 摘除时只迁入去重环里最新完成的一条：浏览器同一时刻只有一条命令在途，更早的结果都已送达，迁入它们只会挤掉其他 page 的 Navigate 与 Drop 回放。
    pub(super) fn retire_processed(&self, page: &str, state: &mut PageState) {
        let Some((event_id, bytes, processed)) = state.processed.take_latest() else {
            return;
        };
        let event = RetiredEvent {
            connection: state.connection.clone(),
            csrf: state.csrf.clone(),
            viewer: state.viewer.clone(),
            processed,
            completed_at: Instant::now(),
        };
        self.push_retired((page.to_string(), event_id), event, bytes);
    }

    fn push_retired(&self, key: super::replay::PageEvent, event: RetiredEvent, bytes: usize) {
        let mut retired = self.inner.retired.lock().unwrap_or_else(|e| e.into_inner());
        retired.push(
            key,
            event,
            bytes,
            self.inner.config.max_retired_events,
            self.inner.config.max_replay_bytes,
        );
        self.inner.has_retired.store(true, Ordering::Release);
    }
}
