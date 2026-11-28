use bytes::Bytes;
use kxed_bench::{CommandResult, USER_GATE_PAYLOAD, USER_GATE_UID};
use kxed_runtime::fabric::{
    AckError, AskHandlerError, ConnId, CountingHandler, Dest, Envelope, FabricHandle, InboundMode,
    MailboxHandler, Reject, Uid, KIND_CONNECTION_PUSH,
};
use kxed_runtime::presence::{
    ClientFrame, FrameSendError, FrameSink, PresenceHandler, PresenceRuntime,
};
use std::future::Future;
use std::pin::Pin;
use std::sync::atomic::{AtomicBool, AtomicU64, Ordering};
use std::sync::{Arc, OnceLock};
use std::time::Duration;

pub(super) struct HandlerSlot {
    initial: Arc<dyn MailboxHandler>,
    installed: OnceLock<Arc<dyn MailboxHandler>>,
}

impl HandlerSlot {
    pub(super) fn new(initial: Arc<dyn MailboxHandler>) -> Arc<Self> {
        Arc::new(Self {
            initial,
            installed: OnceLock::new(),
        })
    }

    pub(super) fn set(&self, handler: Arc<dyn MailboxHandler>) {
        assert!(
            self.installed.set(handler).is_ok(),
            "benchmark mailbox handler may only be installed once"
        );
    }

    fn current(&self) -> &dyn MailboxHandler {
        self.installed.get().unwrap_or(&self.initial).as_ref()
    }
}

impl MailboxHandler for HandlerSlot {
    fn admit(&self, mode: InboundMode, envelope: &Envelope) -> Result<(), Reject> {
        self.current().admit(mode, envelope)
    }

    fn admit_envelope(&self, mode: InboundMode, envelope: &mut Envelope) -> Result<(), Reject> {
        self.current().admit_envelope(mode, envelope)
    }

    fn on_tell(&self, envelope: Envelope) {
        self.current().on_tell(envelope);
    }

    fn route_tell(&self, envelope: Envelope) -> Result<(), Reject> {
        self.current().route_tell(envelope)
    }

    fn on_ask(
        &self,
        envelope: Envelope,
    ) -> Pin<Box<dyn Future<Output = Result<Bytes, AskHandlerError>> + Send>> {
        self.current().on_ask(envelope)
    }
}

pub(super) struct UserHarness {
    bound: AtomicBool,
    received: AtomicU64,
}

impl UserHarness {
    pub(super) fn new() -> Arc<Self> {
        Arc::new(Self {
            bound: AtomicBool::new(false),
            received: AtomicU64::new(0),
        })
    }

    pub(super) fn install(
        self: &Arc<Self>,
        presence: Arc<PresenceRuntime>,
        fallback: Arc<CountingHandler>,
        slot: &HandlerSlot,
    ) {
        let mailbox = Arc::new(BenchMailbox {
            fallback,
            presence: presence.clone(),
        });
        slot.set(PresenceHandler::wrap(presence, mailbox));
    }

    pub(super) fn bind(self: &Arc<Self>, presence: &PresenceRuntime, seq: u64) -> CommandResult {
        self.bound.store(true, Ordering::Release);
        let accepted = presence.bind_user(uid(), ConnId(1), BenchSink { user: self.clone() });
        if accepted.is_err() {
            self.bound.store(false, Ordering::Release);
        }
        result(seq, "bind-user", accepted)
    }

    pub(super) async fn tell(&self, presence: &PresenceRuntime, seq: u64) -> CommandResult {
        let Ok(frame) = ClientFrame::Bytes(payload()).encode() else {
            return result(seq, "tell-user", Err(Reject::TooLarge));
        };
        let delivered = presence
            .fabric
            .tell_acked(
                Dest::User(uid()),
                KIND_CONNECTION_PUSH,
                frame,
                Duration::from_millis(500),
            )
            .await;
        acked_result(seq, "tell-user", delivered)
    }

    pub(super) fn received(&self) -> u64 {
        self.received.load(Ordering::Relaxed)
    }

    pub(super) fn route_count(&self, fabric: &FabricHandle) -> usize {
        fabric.presence().owners(&uid()).len()
    }
}

struct BenchSink {
    user: Arc<UserHarness>,
}

impl FrameSink for BenchSink {
    fn try_send(&self, frame: ClientFrame, _wire_bytes: usize) -> Result<(), FrameSendError> {
        if self.is_closed() {
            return Err(FrameSendError::Closed);
        }
        match frame {
            ClientFrame::Bytes(body) if body.as_ref() == USER_GATE_PAYLOAD => {
                self.user.received.fetch_add(1, Ordering::Relaxed);
                Ok(())
            }
            _ => Err(FrameSendError::Closed),
        }
    }

    fn is_closed(&self) -> bool {
        !self.user.bound.load(Ordering::Acquire)
    }
}

struct BenchMailbox {
    fallback: Arc<CountingHandler>,
    presence: Arc<PresenceRuntime>,
}

impl MailboxHandler for BenchMailbox {
    fn admit(&self, mode: InboundMode, envelope: &Envelope) -> Result<(), Reject> {
        if envelope.kind != KIND_CONNECTION_PUSH {
            return self.fallback.admit(mode, envelope);
        }
        let Dest::User(uid) = &envelope.dest else {
            return Err(Reject::NoRoute);
        };
        self.presence.validate_local_delivery(uid)
    }

    fn on_tell(&self, envelope: Envelope) {
        let _ = self.route_tell(envelope);
    }

    fn route_tell(&self, envelope: Envelope) -> Result<(), Reject> {
        match envelope.kind {
            KIND_CONNECTION_PUSH => self.deliver_user(envelope),
            _ => self.fallback.route_tell(envelope),
        }
    }

    fn on_ask(
        &self,
        envelope: Envelope,
    ) -> Pin<Box<dyn Future<Output = Result<Bytes, AskHandlerError>> + Send>> {
        self.fallback.on_ask(envelope)
    }
}

impl BenchMailbox {
    fn deliver_user(&self, envelope: Envelope) -> Result<(), Reject> {
        let Dest::User(uid) = envelope.dest else {
            return Err(Reject::NoRoute);
        };
        let frame = ClientFrame::decode(&envelope.payload).map_err(|_| Reject::NoRoute)?;
        self.presence.deliver_local(&uid, frame)
    }
}

fn uid() -> Uid {
    Uid(Bytes::from_static(USER_GATE_UID))
}

fn payload() -> Bytes {
    Bytes::from_static(USER_GATE_PAYLOAD)
}

fn result(seq: u64, op: &str, outcome: Result<(), Reject>) -> CommandResult {
    let mut result = CommandResult {
        seq,
        op: op.into(),
        ..CommandResult::default()
    };
    match outcome {
        Ok(()) => result.ok = 1,
        Err(Reject::Busy) => result.busy = 1,
        Err(Reject::NoRoute) => result.no_route = 1,
        Err(_) => result.errors = 1,
    }
    result
}

fn acked_result(seq: u64, op: &str, outcome: Result<(), AckError>) -> CommandResult {
    let mut result = CommandResult {
        seq,
        op: op.into(),
        ..CommandResult::default()
    };
    match outcome {
        Ok(()) => result.ok = 1,
        Err(AckError::Busy | AckError::PeerBusy | AckError::Overloaded) => result.busy = 1,
        Err(AckError::NoRoute) => result.no_route = 1,
        Err(_) => result.errors = 1,
    }
    result
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn result_preserves_exact_no_route() {
        let result = result(9, "tell-user", Err(Reject::NoRoute));
        assert_eq!(result.no_route, 1);
        assert_eq!(result.ok + result.busy + result.errors, 0);
    }

    #[test]
    fn acked_result_preserves_exact_no_route() {
        let result = acked_result(9, "tell-user", Err(AckError::NoRoute));
        assert_eq!(result.no_route, 1);
        assert_eq!(result.ok + result.busy + result.errors, 0);
    }
}
