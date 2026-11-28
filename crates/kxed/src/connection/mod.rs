use crate::events::{
    bounded_websocket_text, event_frame, event_json_reject, event_websocket_text,
    validated_websocket_text,
};
use crate::outbound::{frame_send_reject, ClientFrameSender};
use crate::runtime::{wait_for_watch, Runtime};
use crate::topic::{TopicFanout, TOPICS_PER_CONNECTION_CAPACITY};
use crate::AppCtx;
use axum::extract::ws::Utf8Bytes;
use kxed_core::RequestContext;
use kxed_runtime::event::{event_json_result, Event, EventJsonError};
use kxed_runtime::fabric::{ConnId, Reject, Uid};
use kxed_runtime::presence::{ClientFrame, PresenceRuntime};
use parking_lot::Mutex;
use std::collections::HashMap;
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::{Arc, Weak};
use std::time::Duration;

mod create;
mod filter;
mod public_context;
mod sink;
mod termination;
pub(crate) use create::create_connection;
pub(crate) use filter::{Filtered, OutboundFilter};
pub(crate) use public_context::ConnCtx;
pub(crate) use termination::ConnectionTermination;

pub(crate) struct ConnInner {
    id: ConnId,
    runtime: Weak<Runtime>,
    presence: Arc<PresenceRuntime>,
    topics: TopicFanout,
    out: ClientFrameSender,
    wire: ConnectionWire,
    request: Option<RequestContext>,
    app: AppCtx,
    uid: Mutex<Option<Uid>>,
    joined: Mutex<HashMap<Arc<str>, tokio::sync::OwnedSemaphorePermit>>,
    filter: Arc<OutboundFilter>,
    pub(crate) termination: Arc<ConnectionTermination>,
    cleaned: AtomicBool,
}

impl ConnInner {
    pub(crate) const DRAIN_TIMEOUT: Duration = Duration::from_secs(1);
    /// 等待型发送与 per-connection drain 共用同一个 1s 有界窗口。
    pub(crate) const SEND_WAIT_LIMIT: Duration = Duration::from_secs(1);

    fn send_frame(&self, frame: ClientFrame) -> std::result::Result<(), Reject> {
        if self.termination.is_requested() {
            return Err(Reject::Closed);
        }
        self.send_admitted_frame(frame)
    }

    fn send_admitted_frame(&self, frame: ClientFrame) -> std::result::Result<(), Reject> {
        let wire_bytes = self.wire.validate(&frame)?;
        self.out
            .try_send_admitted(frame, wire_bytes)
            .map_err(frame_send_reject)
    }

    fn send_event<E: Event>(&self, event: &E) -> std::result::Result<(), Reject> {
        if self.termination.is_requested() {
            return Err(Reject::Closed);
        }
        match self.wire {
            ConnectionWire::Binary => self.send_admitted_frame(event_frame(event)?),
            ConnectionWire::WebSocket => {
                let json = event_json_result(E::NAME, event).map_err(EventJsonError::reject)?;
                let text = validated_websocket_text(json, || {}).map_err(event_json_reject)?;
                self.out
                    .try_send_local_websocket_text(text)
                    .map_err(frame_send_reject)
            }
        }
    }

    pub(crate) fn send_text(&self, text: Utf8Bytes) -> std::result::Result<(), Reject> {
        if self.termination.is_requested() {
            return Err(Reject::Closed);
        }
        if !matches!(self.wire, ConnectionWire::WebSocket) {
            return Err(Reject::NoRoute);
        }
        let text = bounded_websocket_text(text)?;
        self.out
            .try_send_local_websocket_text(text)
            .map_err(frame_send_reject)
    }

    /// 唯一的等待型发送路径，等待被 SEND_WAIT_LIMIT 与连接 termination 双重收口。
    pub(crate) async fn send_text_wait(&self, text: Utf8Bytes) -> std::result::Result<(), Reject> {
        if self.termination.is_requested() {
            return Err(Reject::Closed);
        }
        if !matches!(self.wire, ConnectionWire::WebSocket) {
            return Err(Reject::NoRoute);
        }
        let text = bounded_websocket_text(text)?;
        let mut terminated = self.termination.subscribe();
        tokio::select! {
            biased;
            _ = wait_for_watch(&mut terminated) => Err(Reject::Closed),
            _ = tokio::time::sleep(Self::SEND_WAIT_LIMIT) => Err(Reject::Busy),
            result = self.out.send_local_websocket_text(text) => result.map_err(frame_send_reject),
        }
    }

    fn bind(&self, uid: Uid) -> std::result::Result<(), Reject> {
        if self.termination.is_requested() {
            return Err(Reject::Closed);
        }
        if uid.0.len() > kxed_runtime::presence::MAX_UID_BYTES {
            return Err(Reject::TooLarge);
        }
        let mut current = self.uid.lock();
        if self.termination.is_requested() {
            return Err(Reject::Closed);
        }
        if current.as_ref() == Some(&uid) {
            return Ok(());
        }
        self.presence.bind_user_with_validation(
            uid.clone(),
            self.id,
            self.out.clone(),
            kxed_runtime::fabric::MAX_PAYLOAD,
            self.wire.validator(),
        )?;
        let previous = current.replace(uid);
        if let Some(previous) = previous {
            self.presence.untrack_connection(self.id);
            if let Err(error) = self.presence.unbind_user(&previous, self.id) {
                tracing::warn!(?error, "connection rebind presence eviction was partial");
            }
        }
        Ok(())
    }

    pub(crate) fn id(&self) -> ConnId {
        self.id
    }

    pub(crate) fn uid(&self) -> Option<Uid> {
        self.uid.lock().clone()
    }

    fn unbind(&self) -> std::result::Result<(), Reject> {
        if let Some(uid) = self.uid.lock().take() {
            self.presence.untrack_connection(self.id);
            self.presence.unbind_user(&uid, self.id)?;
        }
        Ok(())
    }

    fn join(&self, topic: &str) -> std::result::Result<(), Reject> {
        if self.termination.is_requested() {
            return Err(Reject::Closed);
        }
        if topic.len() > u16::MAX as usize {
            return Err(Reject::TooLarge);
        }
        let mut joined = self.joined.lock();
        if self.termination.is_requested() {
            return Err(Reject::Closed);
        }
        if joined.contains_key(topic) {
            return Ok(());
        }
        if joined.len() >= TOPICS_PER_CONNECTION_CAPACITY {
            self.topics.record_connection_reject();
            return Err(Reject::Busy);
        }
        let permit = self.topics.reserve()?;
        let topic = self.topics.join(
            topic,
            self.id.0,
            TopicSink {
                sender: self.out.clone(),
                wire: self.wire,
                filter: self.filter.clone(),
            },
        )?;
        joined.insert(topic, permit);
        Ok(())
    }

    fn join_with(&self, topic: &str, meta: bytes::Bytes) -> std::result::Result<(), Reject> {
        let uid = self.uid().ok_or(Reject::NoRoute)?;
        self.join(topic)?;
        self.presence
            .track(topic, self.id, uid, meta)
            .inspect_err(|_| self.leave(topic))
    }

    fn leave(&self, topic: &str) {
        let mut joined = self.joined.lock();
        if let Some((topic, permit)) = joined.remove_entry(topic) {
            self.presence.untrack(&topic, self.id);
            self.topics.leave(&topic, self.id.0);
            drop(permit);
        }
    }

    fn cleanup(&self) {
        if self.cleaned.swap(true, Ordering::AcqRel) {
            return;
        }
        if let Some(request) = &self.request {
            request.cancel();
        }
        self.presence.untrack_connection(self.id);
        if let Err(error) = self.unbind() {
            tracing::warn!(?error, "connection presence eviction was partial");
        }
        let joined = std::mem::take(&mut *self.joined.lock());
        self.topics.leave_all(self.id.0, joined);
        if let Some(runtime) = self.runtime.upgrade() {
            let removed = {
                let mut connections = runtime.connections.lock();
                let removed = connections.remove(&self.id.0).is_some();
                if removed {
                    runtime.connection_count_sub(1);
                }
                removed
            };
            if removed {
                runtime.publish_connection_count();
            }
        }
    }

    pub(crate) fn terminate(&self) {
        self.termination.request();
    }

    pub(crate) fn close(&self) -> std::result::Result<(), Reject> {
        self.terminate();
        Ok(())
    }
}

pub(crate) struct ConnectionOwnerGuard(pub(crate) Arc<ConnInner>);

impl Drop for ConnectionOwnerGuard {
    fn drop(&mut self) {
        self.0.terminate();
        self.0.cleanup();
    }
}

#[derive(Clone, Copy)]
pub(crate) enum ConnectionWire {
    Binary,
    WebSocket,
}

impl ConnectionWire {
    pub(crate) fn validate(self, frame: &ClientFrame) -> std::result::Result<usize, Reject> {
        self.validate_detailed(frame)
            .map_err(kxed_runtime::presence::FrameDeliveryError::reject)
    }

    fn validate_detailed(
        self,
        frame: &ClientFrame,
    ) -> std::result::Result<usize, kxed_runtime::presence::FrameDeliveryError> {
        let payload_len = validate_binary_frame(frame)?;
        if matches!(self, Self::WebSocket) && matches!(frame, ClientFrame::Event { .. }) {
            return event_websocket_text(frame)
                .map(|text| text.len())
                .map_err(Into::into);
        }
        Ok(payload_len)
    }

    fn validator(self) -> kxed_runtime::presence::FrameValidator {
        match self {
            Self::Binary => {
                kxed_runtime::presence::FrameValidator::binary(validate_presence_binary_frame)
            }
            Self::WebSocket => {
                kxed_runtime::presence::FrameValidator::websocket(validate_websocket_frame)
            }
        }
    }
}

pub(crate) fn validate_binary_frame(frame: &ClientFrame) -> std::result::Result<usize, Reject> {
    let payload_len = match frame {
        ClientFrame::Event { body, .. } | ClientFrame::Bytes(body) => body.len(),
    };
    if payload_len > kxed_runtime::fabric::MAX_PAYLOAD {
        Err(Reject::TooLarge)
    } else {
        Ok(payload_len)
    }
}

fn validate_websocket_frame(
    frame: &ClientFrame,
) -> std::result::Result<usize, kxed_runtime::presence::FrameDeliveryError> {
    ConnectionWire::WebSocket.validate_detailed(frame)
}

fn validate_presence_binary_frame(
    frame: &ClientFrame,
) -> std::result::Result<usize, kxed_runtime::presence::FrameDeliveryError> {
    validate_binary_frame(frame).map_err(Into::into)
}

#[derive(Clone)]
pub(crate) struct TopicSink {
    pub(crate) sender: ClientFrameSender,
    pub(crate) wire: ConnectionWire,
    pub(crate) filter: Arc<OutboundFilter>,
}

impl Drop for ConnInner {
    fn drop(&mut self) {
        self.terminate();
        self.cleanup();
    }
}
