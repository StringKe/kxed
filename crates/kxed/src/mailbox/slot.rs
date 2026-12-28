use super::DispatchFuture;
use bytes::Bytes;
use kxed_runtime::fabric::{
    AskHandlerError, Envelope, EnvelopeParts, InboundMode, MailboxHandler, Reject, ReplyParts,
    is_presence_control_kind,
};
use std::future::Future;
use std::pin::Pin;
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::{Arc, OnceLock};

pub(crate) struct HandlerSlot {
    inner: OnceLock<Arc<dyn MailboxHandler>>,
    closed: AtomicBool,
}

impl HandlerSlot {
    pub(crate) fn new() -> Self {
        Self {
            inner: OnceLock::new(),
            closed: AtomicBool::new(false),
        }
    }

    pub(crate) fn install(
        &self,
        handler: Arc<dyn MailboxHandler>,
    ) -> std::result::Result<(), &'static str> {
        if self.closed.load(Ordering::Acquire) {
            return Err("mailbox handler slot is closed");
        }
        self.inner
            .set(handler)
            .map_err(|_| "mailbox handler was already installed")
    }

    pub(crate) fn close(&self) {
        self.closed.store(true, Ordering::Release);
    }

    // presence 控制帧的豁免口径与 MailboxRouter 和 fabric kind_policy 一致：退出中的进程仍要收下对端的最终快照。
    // 关闭是终局，回 Closed 让对端按未送达处理，而不是当成背压退避。
    fn route(&self, kind: u16) -> Result<&Arc<dyn MailboxHandler>, Reject> {
        if self.closed.load(Ordering::Acquire) && !is_presence_control_kind(kind) {
            return Err(Reject::Closed);
        }
        self.inner.get().ok_or(Reject::Busy)
    }

    // 关闭只在 admission 判定：handler 错误无法表达未送达，已接纳的 ask 照常交给 handler。
    fn ask_route(&self) -> Result<&Arc<dyn MailboxHandler>, &'static [u8]> {
        self.inner.get().ok_or(&b"runtime booting"[..])
    }
}

fn ask_rejection(reason: &'static [u8]) -> DispatchFuture {
    Box::pin(async move { Err(AskHandlerError::from(Bytes::from_static(reason))) })
}

impl MailboxHandler for HandlerSlot {
    fn admit(&self, mode: InboundMode, envelope: &Envelope) -> Result<(), Reject> {
        self.route(envelope.kind)?.admit(mode, envelope)
    }

    fn admit_envelope(&self, mode: InboundMode, envelope: &mut Envelope) -> Result<(), Reject> {
        self.route(envelope.kind)?.admit_envelope(mode, envelope)
    }

    // fabric 内核只握有 HandlerSlot：这里若不转发 parts 方法，segmented 帧会落到 trait 默认拒绝上，
    // router 的 parts 表在真实 wire 路径永远不可达。
    fn admit_parts(&self, mode: InboundMode, parts: &EnvelopeParts) -> Result<(), Reject> {
        self.route(parts.envelope().kind)?.admit_parts(mode, parts)
    }

    fn admit_envelope_parts(
        &self,
        mode: InboundMode,
        parts: &mut EnvelopeParts,
    ) -> Result<(), Reject> {
        self.route(parts.envelope().kind)?
            .admit_envelope_parts(mode, parts)
    }

    fn on_tell(&self, envelope: Envelope) {
        if let Err(reject) = self.route_tell(envelope) {
            tracing::warn!(?reject, "runtime mailbox rejected accepted Tell");
        }
    }

    fn route_tell(&self, envelope: Envelope) -> Result<(), Reject> {
        self.route(envelope.kind)?.route_tell(envelope)
    }

    fn route_tell_parts(&self, parts: EnvelopeParts) -> Result<(), Reject> {
        self.route(parts.envelope().kind)?.route_tell_parts(parts)
    }

    fn on_ask(&self, envelope: Envelope) -> DispatchFuture {
        match self.ask_route() {
            Ok(handler) => handler.on_ask(envelope),
            Err(reason) => ask_rejection(reason),
        }
    }

    fn on_ask_parts(
        &self,
        parts: EnvelopeParts,
    ) -> Pin<Box<dyn Future<Output = Result<ReplyParts, AskHandlerError>> + Send>> {
        match self.ask_route() {
            Ok(handler) => handler.on_ask_parts(parts),
            Err(reason) => {
                Box::pin(async move { Err(AskHandlerError::from(Bytes::from_static(reason))) })
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use super::{DispatchFuture, HandlerSlot};
    use bytes::Bytes;
    use kxed_runtime::fabric::Reject;
    use kxed_runtime::fabric::{
        Dest, Envelope, InboundMode, KIND_EVENT, KIND_PRESENCE_PUT, KIND_RESIDENT_RELEASE,
        MailboxHandler,
    };
    use std::sync::{Arc, Mutex};

    #[derive(Default)]
    struct Recorder {
        routed: Mutex<Vec<u16>>,
    }

    impl MailboxHandler for Recorder {
        fn on_tell(&self, envelope: Envelope) {
            self.routed.lock().unwrap().push(envelope.kind);
        }

        fn on_ask(&self, envelope: Envelope) -> DispatchFuture {
            self.routed.lock().unwrap().push(envelope.kind);
            Box::pin(async { Ok(Bytes::from_static(b"served")) })
        }
    }

    fn envelope(kind: u16) -> Envelope {
        Envelope {
            id: 7,
            corr: 0,
            kind,
            dest: Dest::Local,
            payload: Bytes::from_static(b"snapshot"),
            want_ack: true,
            source: None,
            source_generation: None,
            route_applied: false,
            trace: None,
        }
    }

    #[test]
    fn a_closed_slot_keeps_accepting_presence_control_frames() {
        let slot = HandlerSlot::new();
        let recorder = Arc::new(Recorder::default());
        slot.install(recorder.clone()).expect("install recorder");
        slot.close();

        slot.admit(InboundMode::RemoteTell, &envelope(KIND_PRESENCE_PUT))
            .expect("presence 控制帧在退出期必须被接纳");
        slot.route_tell(envelope(KIND_PRESENCE_PUT))
            .expect("presence 控制帧在退出期必须继续路由");

        assert_eq!(
            slot.admit(InboundMode::RemoteTell, &envelope(KIND_EVENT)),
            Err(Reject::Closed)
        );
        assert_eq!(slot.route_tell(envelope(KIND_EVENT)), Err(Reject::Closed));
        assert_eq!(
            recorder.routed.lock().unwrap().as_slice(),
            [KIND_PRESENCE_PUT]
        );
    }

    #[test]
    fn a_closed_slot_refuses_resident_release_asks_as_never_delivered() {
        let slot = HandlerSlot::new();
        slot.install(Arc::new(Recorder::default()))
            .expect("install recorder");
        slot.close();

        let mut release = envelope(KIND_RESIDENT_RELEASE);
        assert_eq!(
            slot.admit(InboundMode::RemoteAsk, &release),
            Err(Reject::Closed)
        );
        assert_eq!(
            slot.admit_envelope(InboundMode::RemoteAsk, &mut release),
            Err(Reject::Closed)
        );
    }

    #[tokio::test]
    async fn an_ask_admitted_before_close_still_reaches_the_handler() {
        let slot = HandlerSlot::new();
        let recorder = Arc::new(Recorder::default());
        slot.install(recorder.clone()).expect("install recorder");
        slot.admit(InboundMode::RemoteAsk, &envelope(KIND_RESIDENT_RELEASE))
            .expect("关闭前的 release 被接纳");
        slot.close();

        let reply = slot.on_ask(envelope(KIND_RESIDENT_RELEASE)).await;

        assert_eq!(reply, Ok(Bytes::from_static(b"served")));
        assert_eq!(
            recorder.routed.lock().unwrap().as_slice(),
            [KIND_RESIDENT_RELEASE]
        );
    }
}
