use super::DispatchFut;
use bytes::Bytes;
use kxed_fabric::{
    AskHandlerError, Envelope, EnvelopeParts, InboundMode, MailboxHandler, Reject, ReplyParts,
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
}

impl MailboxHandler for HandlerSlot {
    fn admit(&self, mode: InboundMode, envelope: &Envelope) -> Result<(), Reject> {
        if self.closed.load(Ordering::Acquire) {
            return Err(Reject::Busy);
        }
        self.inner.get().ok_or(Reject::Busy)?.admit(mode, envelope)
    }

    fn admit_envelope(&self, mode: InboundMode, envelope: &mut Envelope) -> Result<(), Reject> {
        if self.closed.load(Ordering::Acquire) {
            return Err(Reject::Busy);
        }
        self.inner
            .get()
            .ok_or(Reject::Busy)?
            .admit_envelope(mode, envelope)
    }

    // fabric 内核只握有 HandlerSlot：parts 方法不在此转发，segmented 帧会死在
    // trait 默认拒绝上，router 的 parts 表在真实 wire 路径永远不可达。
    fn admit_parts(&self, mode: InboundMode, parts: &EnvelopeParts) -> Result<(), Reject> {
        if self.closed.load(Ordering::Acquire) {
            return Err(Reject::Busy);
        }
        self.inner
            .get()
            .ok_or(Reject::Busy)?
            .admit_parts(mode, parts)
    }

    fn admit_envelope_parts(
        &self,
        mode: InboundMode,
        parts: &mut EnvelopeParts,
    ) -> Result<(), Reject> {
        if self.closed.load(Ordering::Acquire) {
            return Err(Reject::Busy);
        }
        self.inner
            .get()
            .ok_or(Reject::Busy)?
            .admit_envelope_parts(mode, parts)
    }

    fn on_tell(&self, envelope: Envelope) {
        if let Err(reject) = self.route_tell(envelope) {
            tracing::warn!(?reject, "runtime mailbox rejected accepted Tell");
        }
    }

    fn route_tell(&self, envelope: Envelope) -> Result<(), Reject> {
        if self.closed.load(Ordering::Acquire) {
            return Err(Reject::Busy);
        }
        self.inner.get().ok_or(Reject::Busy)?.route_tell(envelope)
    }

    fn route_tell_parts(&self, parts: EnvelopeParts) -> Result<(), Reject> {
        if self.closed.load(Ordering::Acquire) {
            return Err(Reject::Busy);
        }
        self.inner
            .get()
            .ok_or(Reject::Busy)?
            .route_tell_parts(parts)
    }

    fn on_ask(&self, envelope: Envelope) -> DispatchFut {
        if self.closed.load(Ordering::Acquire) {
            return Box::pin(async {
                Err(AskHandlerError::from(Bytes::from_static(b"runtime closed")))
            });
        }
        self.inner.get().map_or_else(
            || {
                Box::pin(async {
                    Err(AskHandlerError::from(Bytes::from_static(
                        b"runtime booting",
                    )))
                }) as DispatchFut
            },
            |handler| handler.on_ask(envelope),
        )
    }

    // lifecycle 守卫沿用 on_ask 的字面错误，segmented 与否不影响关闭/启动期的回答。
    fn on_ask_parts(
        &self,
        parts: EnvelopeParts,
    ) -> Pin<Box<dyn Future<Output = Result<ReplyParts, AskHandlerError>> + Send>> {
        if self.closed.load(Ordering::Acquire) {
            return Box::pin(async {
                Err(AskHandlerError::from(Bytes::from_static(b"runtime closed")))
            });
        }
        match self.inner.get() {
            Some(handler) => handler.on_ask_parts(parts),
            None => Box::pin(async {
                Err(AskHandlerError::from(Bytes::from_static(
                    b"runtime booting",
                )))
            }),
        }
    }
}
