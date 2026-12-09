mod dispatch;
mod slot;
#[cfg(test)]
mod tests;

#[cfg(feature = "fuzz")]
pub(crate) use dispatch::dispatch_envelope;
#[cfg(test)]
pub(crate) use dispatch::dispatch_error_from_ask;
#[cfg(test)]
pub(crate) use dispatch::dispatch_registration;
#[cfg(not(test))]
use dispatch::dispatch_registration;
pub use dispatch::{
    decode_dispatch_args, dispatch_error_from_reject, dispatch_local_until, dispatch_remote,
    dispatch_remote_until, dispatch_remote_until_detailed, dispatch_reply_bytes, dispatch_request,
    dispatch_request_bytes, dispatch_route, DispatchCall, DispatchError, DispatchFuture,
    DispatchProbe, DispatchRegistration, DispatchRemoteError, DispatchReply, DispatchRequest,
    DispatchRoute, EncodedLocal, ExactLocal, ReplyChecked, ReplyProbe, ReplyRejected,
    ReplyUnchecked, ReplyWire, SelectEncoded, SelectExact, WireExact, DISPATCH_KIND,
};
pub(crate) use dispatch::{initialize_dispatch_registry, render_dispatch_metrics, DispatchLoad};
pub(crate) use slot::HandlerSlot;

use crate::server::{ReceiverRejectMetrics, Runtime};
use crate::topic::fanout_local;
use kxed_utils::log_gate::LogWindow;
use crate::topic::TopicFanout;
use crate::AppCtx;
use bytes::Bytes;
use dispatch::{
    invoke_dispatch, split_key, ContainedDispatch, DISPATCH_TIMEOUT_PAYLOAD,
    SCHEMA_MISMATCH_PAYLOAD,
};
use kxed_runtime::event::EventService;
use kxed_runtime::fabric::{
    AskHandlerError, Dest, Envelope, FabricHandle, MailboxHandler, ProcessCapabilities, Reject,
    KIND_BROADCAST, KIND_BROADCAST_EVENT, KIND_CONNECTION_EVENT, KIND_CONNECTION_PUSH, KIND_EVENT,
    KIND_PRESENCE_EVICT, KIND_PRESENCE_PUT, KIND_PRESENCE_SYNC,
};
use kxed_runtime::presence::{ClientFrame, PresenceRuntime};
use std::sync::{Arc, Weak};
use std::time::{Duration, Instant};

pub(crate) struct AppMailbox {
    pub(crate) presence: Arc<PresenceRuntime>,
    pub(crate) topics: TopicFanout,
    pub(crate) events: Arc<EventService>,
    pub(crate) fabric: FabricHandle,
    pub(crate) capabilities: ProcessCapabilities,
    pub(crate) dispatch_load: Arc<DispatchLoad>,
    pub(crate) connection_push_rejects: Arc<ReceiverRejectMetrics>,
    pub(crate) runtime: Weak<Runtime>,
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
        fanout_local(
            &self.topics,
            topic,
            remote_event_frame(envelope.corr, &envelope.payload),
        )
    }

    fn record_remote_topic_result(&self, result: std::result::Result<(), Reject>) {
        if result.is_err() {
            self.fabric.metrics().record_topic_partial_busy();
        }
    }

    fn dispatch(&self, envelope: Envelope) -> DispatchFuture {
        let routed = split_key(&envelope.payload);
        // 本机未登记该键时在 handler 之前拒绝，调用方确认未执行后改投。
        let Some((registration, frame)) = routed.and_then(|(key, frame)| {
            dispatch_registration(key).map(|registration| (registration, frame))
        }) else {
            return refuse(SCHEMA_MISMATCH_PAYLOAD);
        };
        let Some(runtime) = self.runtime.upgrade() else {
            return refuse(b"closed");
        };
        let active = self.dispatch_load.enter();
        let app = AppCtx::new(runtime.plugin_state.clone());
        let handler = ContainedDispatch::new(
            invoke_dispatch(registration, app, frame),
            self.runtime.clone(),
            registration.name,
        );
        // 调用方的 CancelAsk 是尽力而为，接收侧按本机 `dispatch.timeout` 自行截断，Mailbox drain 才有上界。
        let timeout = runtime.limits.dispatch_timeout;
        Box::pin(async move {
            let _active = active;
            tokio::time::timeout(timeout, handler)
                .await
                .unwrap_or_else(|_| {
                    Err(AskHandlerError::from(Bytes::from_static(
                        DISPATCH_TIMEOUT_PAYLOAD,
                    )))
                })
        })
    }
}

fn refuse(reason: &'static [u8]) -> DispatchFuture {
    Box::pin(async move { Err(AskHandlerError::from(Bytes::from_static(reason))) })
}

/// 远端 Tell 被拒随对端流量逐帧放大：计数器逐条记，日志经窗口限流，拒绝原因由 `on_tell` 统一出口。
static TELL_REJECT_LOG: LogWindow = LogWindow::new(Duration::from_secs(30));

fn log_tell_reject(window: &LogWindow, kind: u16, reject: Reject) {
    if let Some(suppressed) = window.admit(Instant::now()) {
        tracing::warn!(
            wire_kind = kind,
            ?reject,
            suppressed,
            "application mailbox rejected accepted Tell"
        );
    }
}

/// 远端 payload 是 Fabric 读缓冲的零拷贝切片，排队时钉住整块缓冲而出站预算只计 body 长度；
/// 复制成独立分配后连接与进程预算计的就是实际保留的字节。
fn remote_event_frame(tag: u128, payload: &[u8]) -> ClientFrame {
    ClientFrame::event(tag.to_le_bytes(), Bytes::copy_from_slice(payload))
}

impl MailboxHandler for AppMailbox {
    fn on_tell(&self, envelope: Envelope) {
        let kind = envelope.kind;
        if let Err(reject) = self.route_tell(envelope) {
            log_tell_reject(&TELL_REJECT_LOG, kind, reject);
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
                let trace = envelope
                    .trace
                    .as_ref()
                    .map(kxed_core::TraceContext::from_bytes);
                self.events.accept_traced(name, envelope.payload, trace)
            }
            KIND_BROADCAST => {
                let result = self.deliver_remote_broadcast(envelope);
                self.record_remote_topic_result(result);
                result
            }
            KIND_BROADCAST_EVENT => {
                let result = self.deliver_remote_broadcast_event(envelope);
                self.record_remote_topic_result(result);
                result
            }
            KIND_CONNECTION_PUSH => {
                let accepted = match (&envelope.dest, ClientFrame::decode(&envelope.payload)) {
                    (Dest::User(uid), Ok(frame)) => self.presence.deliver_local(uid, frame),
                    _ => Err(Reject::NoRoute),
                };
                if let Err(reject) = accepted {
                    self.connection_push_rejects.record(reject);
                }
                accepted
            }
            KIND_CONNECTION_EVENT => {
                let accepted = match &envelope.dest {
                    Dest::User(uid) => self
                        .presence
                        .deliver_local(uid, remote_event_frame(envelope.corr, &envelope.payload)),
                    _ => Err(Reject::NoRoute),
                };
                if let Err(reject) = accepted {
                    self.connection_push_rejects.record(reject);
                }
                accepted
            }
            _ => Err(Reject::NoRoute),
        }
    }

    fn on_ask(&self, envelope: Envelope) -> DispatchFuture {
        if !self
            .capabilities
            .contains(ProcessCapabilities::TASK_EXECUTION)
        {
            return refuse(b"node is not task eligible");
        }
        if envelope.kind == DISPATCH_KIND {
            return self.dispatch(envelope);
        }
        refuse(b"no dispatch handler")
    }
}
