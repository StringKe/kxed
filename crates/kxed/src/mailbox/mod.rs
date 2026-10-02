mod dispatch;
mod dispatch_load;
mod dispatch_local;
mod dispatch_wire;
#[cfg(test)]
mod reject_log_tests;
mod slot;

#[cfg(test)]
pub(crate) use dispatch::app_error_from_ask;
#[cfg(test)]
pub(crate) use dispatch::dispatch_registration;
#[cfg(not(test))]
use dispatch::dispatch_registration;
pub(crate) use dispatch::initialize_dispatch_registry;
pub use dispatch::{
    dispatch_deadline, dispatch_error_from_reject, dispatch_remote, dispatch_remote_until,
    dispatch_remote_until_detailed, dispatch_route, DispatchCall, DispatchFut, DispatchReg,
    DispatchRemoteError, DispatchRoute,
};
pub(crate) use dispatch_load::DispatchLoad;
pub use dispatch_local::dispatch_local_until;
pub(crate) use dispatch_wire::render_dispatch_metrics;
pub use dispatch_wire::{
    dispatch_reply_bytes, dispatch_request, dispatch_request_bytes, DispatchReply, DispatchRequest,
};
pub(crate) use slot::HandlerSlot;

use crate::events::fanout_local;
use crate::log_window::LogWindow;
use crate::Runtime;
use crate::{
    AskHandlerError, Bytes, ClientFrame, Dest, Envelope, EventService, FabricHandle,
    MailboxHandler, NodeCapabilities, PresenceRuntime, ReceiverRejectMetrics, Reject, TopicFanout,
    KIND_BROADCAST, KIND_BROADCAST_EVENT, KIND_CONNECTION_EVENT, KIND_CONNECTION_PUSH, KIND_EVENT,
    KIND_PRESENCE_EVICT, KIND_PRESENCE_PUT, KIND_PRESENCE_SYNC,
};
use dispatch::DEFAULT_DISPATCH_TIMEOUT;
use dispatch_wire::DISPATCH_TIMEOUT_PAYLOAD;
use futures_util::FutureExt;
use std::panic::AssertUnwindSafe;
use std::sync::{Arc, Weak};
use std::time::{Duration, Instant};

pub(crate) struct AppMailbox {
    pub(crate) presence: Arc<PresenceRuntime>,
    pub(crate) topics: TopicFanout,
    pub(crate) events: Arc<EventService>,
    pub(crate) fabric: FabricHandle,
    pub(crate) capabilities: NodeCapabilities,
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
}

/// 远端 Tell 被拒随对端流量逐帧放大：计数器逐条记，日志经窗口限流，拒绝原因由 `on_tell` 统一出口。
static TELL_REJECT_LOG: LogWindow = LogWindow::new(Duration::from_secs(30));

fn log_tell_reject(window: &LogWindow, kind: u16, reject: Reject) {
    if let Some(suppressed) = window.admit(Instant::now()) {
        tracing::warn!(
            kind,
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
                self.events.accept(name, envelope.payload)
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
            let active = self.dispatch_load.enter();
            let future = dispatch_wire::invoke_dispatch(registration, envelope.payload);
            let runtime = self.runtime.clone();
            // 调用方的 CancelAsk 是尽力而为，接收侧按调用方同一期限自行截断，Mailbox drain 才有上界。
            return Box::pin(async move {
                let _active = active;
                let handler = AssertUnwindSafe(kxed_core::within_handler_future(future));
                let Ok(outcome) =
                    tokio::time::timeout(DEFAULT_DISPATCH_TIMEOUT, handler.catch_unwind()).await
                else {
                    return Err(AskHandlerError::from(Bytes::from_static(
                        DISPATCH_TIMEOUT_PAYLOAD,
                    )));
                };
                outcome.unwrap_or_else(|_| {
                    if let Some(runtime) = runtime.upgrade() {
                        runtime.handler_panicked("dispatch", registration.name);
                    }
                    Err(AskHandlerError::from(Bytes::from_static(
                        kxed_fabric::HANDLER_PANIC_PAYLOAD,
                    )))
                })
            });
        }
        Box::pin(async {
            Err(AskHandlerError::from(Bytes::from_static(
                b"no dispatch handler",
            )))
        })
    }
}

#[cfg(test)]
mod slot_parts_tests {
    // slot 是 fabric 内核与 router 之间唯一的一层：parts 方法在这里断链，
    // router 侧全部 parts 测试都证明不了真实 wire 路径可达。
    use super::slot::HandlerSlot;
    use crate::{AskHandlerError, Bytes, Dest, Envelope, MailboxHandler, Reject};
    use kxed_fabric::{EnvelopeParts, InboundMode, ReplyParts, KIND_PLUGIN_SESSION};
    use std::future::Future;
    use std::pin::Pin;
    use std::sync::{Arc, Mutex};

    type AskFut = Pin<Box<dyn Future<Output = Result<Bytes, AskHandlerError>> + Send>>;
    type AskPartsFut = Pin<Box<dyn Future<Output = Result<ReplyParts, AskHandlerError>> + Send>>;

    #[derive(Default)]
    struct Recorder {
        touched: Mutex<Vec<&'static str>>,
    }

    impl MailboxHandler for Recorder {
        fn on_tell(&self, _envelope: Envelope) {}

        fn on_ask(&self, _envelope: Envelope) -> AskFut {
            Box::pin(async { Err(AskHandlerError::from(Bytes::from_static(b"unused"))) })
        }

        fn admit_parts(&self, _mode: InboundMode, _parts: &EnvelopeParts) -> Result<(), Reject> {
            self.touched.lock().unwrap().push("admit_parts");
            Ok(())
        }

        fn admit_envelope_parts(
            &self,
            _mode: InboundMode,
            _parts: &mut EnvelopeParts,
        ) -> Result<(), Reject> {
            self.touched.lock().unwrap().push("admit_envelope_parts");
            Ok(())
        }

        fn route_tell_parts(&self, _parts: EnvelopeParts) -> Result<(), Reject> {
            self.touched.lock().unwrap().push("route_tell_parts");
            Ok(())
        }

        fn on_ask_parts(&self, parts: EnvelopeParts) -> AskPartsFut {
            self.touched.lock().unwrap().push("on_ask_parts");
            let payload = parts.payload.clone();
            Box::pin(async move { ReplyParts::plain(payload) })
        }
    }

    fn segmented_parts() -> EnvelopeParts {
        EnvelopeParts::segmented(
            Envelope {
                id: 1,
                corr: 0,
                kind: KIND_PLUGIN_SESSION,
                dest: Dest::Local,
                payload: Bytes::from_static(b"body"),
                want_ack: false,
                source: None,
                source_generation: None,
                route_applied: false,
            },
            Bytes::from_static(b"route-header"),
        )
        .expect("KIND_PLUGIN_SESSION 允许携带 metadata")
    }

    #[tokio::test]
    async fn slot_dispatches_segmented_frames_to_the_installed_handler() {
        let slot = HandlerSlot::new();
        let recorder = Arc::new(Recorder::default());
        slot.install(recorder.clone()).expect("install recorder");
        let parts = segmented_parts();

        slot.admit_parts(InboundMode::LocalTell, &parts)
            .expect("admit_parts 必须穿透 slot");
        let mut commit = parts.clone();
        slot.admit_envelope_parts(InboundMode::LocalTell, &mut commit)
            .expect("admit_envelope_parts 必须穿透 slot");
        slot.route_tell_parts(parts.clone())
            .expect("route_tell_parts 必须穿透 slot");
        let reply = slot
            .on_ask_parts(parts)
            .await
            .expect("on_ask_parts 必须穿透 slot");

        assert_eq!(reply.payload(), &Bytes::from_static(b"body"));
        assert_eq!(
            recorder.touched.lock().unwrap().as_slice(),
            [
                "admit_parts",
                "admit_envelope_parts",
                "route_tell_parts",
                "on_ask_parts",
            ]
        );
    }

    #[tokio::test]
    async fn closed_slot_rejects_parts_frames_with_lifecycle_guards() {
        let slot = HandlerSlot::new();
        slot.install(Arc::new(Recorder::default()))
            .expect("install recorder");
        slot.close();
        let parts = segmented_parts();

        assert_eq!(
            slot.admit_parts(InboundMode::LocalAsk, &parts),
            Err(Reject::Closed)
        );
        let mut commit = parts.clone();
        assert_eq!(
            slot.admit_envelope_parts(InboundMode::LocalAsk, &mut commit),
            Err(Reject::Closed)
        );
        assert_eq!(slot.route_tell_parts(parts), Err(Reject::Closed));
    }

    #[tokio::test]
    async fn slot_without_handler_rejects_parts_admission_until_boot_completes() {
        let slot = HandlerSlot::new();
        let parts = segmented_parts();

        assert_eq!(
            slot.admit_parts(InboundMode::LocalAsk, &parts),
            Err(Reject::Busy)
        );
        assert_eq!(
            slot.on_ask_parts(parts).await,
            Err(AskHandlerError::from(Bytes::from_static(
                b"runtime booting"
            )))
        );
    }
}
