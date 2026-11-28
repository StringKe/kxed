use super::{AskHandlerError, Dest, NodeId, Reject};
use crate::fabric::parts::{EnvelopeParts, ReplyParts};
use bytes::Bytes;
use std::future::Future;
use std::pin::Pin;

/// trace context 在 wire 上的定长字节数：16 字节 trace id、8 字节 span id、1 字节 flags。
pub const TRACE_LEN: usize = 25;

#[derive(Clone, Debug)]
pub struct Envelope {
    pub id: u128,
    pub corr: u128,
    pub kind: u16,
    pub dest: Dest,
    pub payload: Bytes,
    pub want_ack: bool,
    /// 原样携带的 trace context 字节；Fabric 不解释内容，与 tracing 类型的转换由调用方完成。
    pub trace: Option<[u8; TRACE_LEN]>,
    #[doc(hidden)]
    pub source: Option<NodeId>,
    #[doc(hidden)]
    pub source_generation: Option<u64>,
    #[doc(hidden)]
    pub route_applied: bool,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum InboundMode {
    LocalTell,
    LocalAsk,
    RemoteTell,
    RemoteAsk,
}

impl InboundMode {
    pub const fn is_ask(self) -> bool {
        matches!(self, Self::LocalAsk | Self::RemoteAsk)
    }

    pub const fn is_remote(self) -> bool {
        matches!(self, Self::RemoteTell | Self::RemoteAsk)
    }
}

pub trait MailboxHandler: Send + Sync + 'static {
    fn admit(&self, _mode: InboundMode, _env: &Envelope) -> Result<(), Reject> {
        Ok(())
    }

    #[doc(hidden)]
    fn admit_envelope(&self, mode: InboundMode, env: &mut Envelope) -> Result<(), Reject> {
        self.admit(mode, env)
    }

    #[doc(hidden)]
    fn admit_parts(&self, mode: InboundMode, parts: &EnvelopeParts) -> Result<(), Reject> {
        if !parts.metadata().is_empty() {
            return Err(Reject::NoRoute);
        }
        self.admit(mode, parts.envelope())
    }

    #[doc(hidden)]
    fn admit_envelope_parts(
        &self,
        mode: InboundMode,
        parts: &mut EnvelopeParts,
    ) -> Result<(), Reject> {
        if !parts.metadata().is_empty() {
            return Err(Reject::NoRoute);
        }
        self.admit_envelope(mode, parts.envelope_mut())
    }

    fn on_tell(&self, env: Envelope);

    fn route_tell(&self, env: Envelope) -> Result<(), Reject> {
        self.on_tell(env);
        Ok(())
    }

    #[doc(hidden)]
    fn route_tell_parts(&self, parts: EnvelopeParts) -> Result<(), Reject> {
        if !parts.metadata().is_empty() {
            return Err(Reject::NoRoute);
        }
        self.route_tell(parts.into_envelope())
    }

    fn on_ask(
        &self,
        env: Envelope,
    ) -> Pin<Box<dyn Future<Output = Result<Bytes, AskHandlerError>> + Send>>;

    #[doc(hidden)]
    fn on_ask_parts(
        &self,
        parts: EnvelopeParts,
    ) -> Pin<Box<dyn Future<Output = Result<ReplyParts, AskHandlerError>> + Send>> {
        if !parts.metadata().is_empty() {
            return Box::pin(async { Err(AskHandlerError::TooLarge) });
        }
        let future = self.on_ask(parts.into_envelope());
        Box::pin(async move { future.await.and_then(ReplyParts::plain) })
    }
}
