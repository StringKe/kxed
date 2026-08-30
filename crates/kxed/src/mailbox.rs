mod dispatch;
mod slot;

#[cfg(test)]
pub(crate) use dispatch::app_error_from_ask;
use dispatch::dispatch_registration;
pub(crate) use dispatch::initialize_dispatch_registry;
pub use dispatch::{
    dispatch_deadline, dispatch_error_from_reject, dispatch_local_until, dispatch_remote,
    dispatch_remote_until, dispatch_remote_until_detailed, dispatch_route, DispatchCall,
    DispatchFut, DispatchReg, DispatchRemoteError, DispatchReply, DispatchRoute,
};
pub(crate) use slot::HandlerSlot;

use crate::events::fanout_local;
use crate::{
    AskHandlerError, Bytes, ClientFrame, Dest, Envelope, EventService, FabricHandle,
    MailboxHandler, NodeCapabilities, PresenceRuntime, ReceiverRejectMetrics, Reject, TopicFanout,
    KIND_BROADCAST, KIND_BROADCAST_EVENT, KIND_CONNECTION_EVENT, KIND_CONNECTION_PUSH, KIND_EVENT,
    KIND_PRESENCE_EVICT, KIND_PRESENCE_PUT, KIND_PRESENCE_SYNC,
};
use std::sync::atomic::Ordering;
use std::sync::Arc;

pub(crate) struct AppMailbox {
    pub(crate) presence: Arc<PresenceRuntime>,
    pub(crate) topics: TopicFanout,
    pub(crate) events: Arc<EventService>,
    pub(crate) fabric: FabricHandle,
    pub(crate) capabilities: NodeCapabilities,
    pub(crate) connection_push_rejects: Arc<ReceiverRejectMetrics>,
}

impl AppMailbox {
    fn deliver_remote_broadcast(&self, envelope: Envelope) -> std::result::Result<(), Reject> {
        let Dest::Topic(topic) = envelope.dest else {
            return Err(Reject::NoRoute);
        };
        let topic = std::str::from_utf8(&topic.0).map_err(|_| Reject::NoRoute)?;
        let frame = ClientFrame::decode(&envelope.payload).map_err(|_| Reject::NoRoute)?;
        fanout_local(&self.topics, topic, frame)
    }

    fn deliver_remote_broadcast_event(
        &self,
        envelope: Envelope,
    ) -> std::result::Result<(), Reject> {
        let Dest::Topic(topic) = envelope.dest else {
            return Err(Reject::NoRoute);
        };
        let topic = std::str::from_utf8(&topic.0).map_err(|_| Reject::NoRoute)?;
        let frame = ClientFrame::event(envelope.corr.to_le_bytes(), envelope.payload);
        fanout_local(&self.topics, topic, frame)
    }

    fn record_remote_topic_result(&self, kind: u16, result: std::result::Result<(), Reject>) {
        if let Err(reject) = result {
            self.fabric
                .metrics()
                .topic_partial_busy
                .fetch_add(1, Ordering::Relaxed);
            tracing::warn!(
                target: "kxed::topic",
                kind,
                ?reject,
                category = "delivery",
                status = "rejected",
                "remote topic fanout was not fully accepted"
            );
        }
    }
}

impl MailboxHandler for AppMailbox {
    fn on_tell(&self, envelope: Envelope) {
        if let Err(reject) = self.route_tell(envelope) {
            tracing::warn!(?reject, "application mailbox rejected accepted Tell");
        }
    }

    fn route_tell(&self, envelope: Envelope) -> std::result::Result<(), Reject> {
        match envelope.kind {
            KIND_PRESENCE_PUT if envelope.route_applied => Ok(()),
            KIND_PRESENCE_PUT => self.presence.apply_put(&envelope),
            KIND_PRESENCE_EVICT if envelope.route_applied => Ok(()),
            KIND_PRESENCE_EVICT => self.presence.apply_evict(&envelope),
            KIND_PRESENCE_SYNC if envelope.route_applied => Ok(()),
            KIND_PRESENCE_SYNC => self.presence.apply_sync(&envelope),
            KIND_EVENT => {
                let Dest::Topic(topic) = envelope.dest else {
                    return Err(Reject::NoRoute);
                };
                let name = std::str::from_utf8(&topic.0).map_err(|_| Reject::NoRoute)?;
                self.events.accept(name, envelope.payload)
            }
            KIND_BROADCAST => {
                let result = self.deliver_remote_broadcast(envelope);
                self.record_remote_topic_result(KIND_BROADCAST, result);
                result
            }
            KIND_BROADCAST_EVENT => {
                let result = self.deliver_remote_broadcast_event(envelope);
                self.record_remote_topic_result(KIND_BROADCAST_EVENT, result);
                result
            }
            KIND_CONNECTION_PUSH => {
                let accepted = match (&envelope.dest, ClientFrame::decode(&envelope.payload)) {
                    (Dest::User(uid), Ok(frame)) => self.presence.deliver_local(uid, frame),
                    _ => Err(Reject::NoRoute),
                };
                if let Err(reject) = accepted {
                    self.connection_push_rejects.record(reject);
                    tracing::warn!(?reject, "remote connection push was not accepted");
                }
                accepted
            }
            KIND_CONNECTION_EVENT => {
                let accepted = match &envelope.dest {
                    Dest::User(uid) => self.presence.deliver_local(
                        uid,
                        ClientFrame::event(envelope.corr.to_le_bytes(), envelope.payload),
                    ),
                    _ => Err(Reject::NoRoute),
                };
                if let Err(reject) = accepted {
                    self.connection_push_rejects.record(reject);
                    tracing::warn!(?reject, "remote connection push was not accepted");
                }
                accepted
            }
            kind if kind > kxed_fabric::KIND_RESERVED => Err(Reject::NoRoute),
            _ => Err(Reject::NoRoute),
        }
    }

    fn on_ask(&self, envelope: Envelope) -> DispatchFut {
        if !self.capabilities.contains(NodeCapabilities::TASK_EXECUTION) {
            return Box::pin(async {
                Err(AskHandlerError::from(Bytes::from_static(
                    b"node is not task eligible",
                )))
            });
        }
        if let Some(registration) = dispatch_registration(envelope.kind) {
            return (registration.call)(envelope.payload);
        }
        Box::pin(async {
            Err(AskHandlerError::from(Bytes::from_static(
                b"no dispatch handler",
            )))
        })
    }
}
