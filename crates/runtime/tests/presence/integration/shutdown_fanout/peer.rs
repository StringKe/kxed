use bytes::Bytes;
use kxed_runtime::fabric::{
    AskHandlerError, Envelope, FabricHandle, FabricSettings, InboundMode, MailboxHandler, NodeId,
    Reject, KIND_CONNECTION_PUSH, KIND_PRESENCE_EVICT, KIND_PRESENCE_PUT, KIND_PRESENCE_SYNC,
};
use kxed_runtime::presence::{ClientFrame, PresenceRuntime};
use std::future::Future;
use std::pin::Pin;
use std::sync::atomic::{AtomicU64, AtomicU8, Ordering};
use std::sync::{Arc, Mutex, Weak};

#[derive(Clone, Copy)]
pub enum Fault {
    Open = 0,
    Busy = 1,
    Reject = 2,
    Closed = 3,
}

pub struct Mailbox {
    presence: Mutex<Weak<PresenceRuntime>>,
    source: Mutex<Option<NodeId>>,
    fault: AtomicU8,
    pub refused: AtomicU64,
}

impl Mailbox {
    pub fn fault(&self, source: NodeId, fault: Fault) {
        *self.source.lock().unwrap() = Some(source);
        self.fault.store(fault as u8, Ordering::Release);
    }
}

impl MailboxHandler for Mailbox {
    fn admit_envelope(&self, _: InboundMode, envelope: &mut Envelope) -> Result<(), Reject> {
        let fault = self.fault.load(Ordering::Acquire);
        if fault != Fault::Open as u8 && envelope.source == *self.source.lock().unwrap() {
            if envelope.kind == KIND_PRESENCE_EVICT {
                return Err(Reject::Busy);
            }
            if envelope.kind == KIND_PRESENCE_SYNC {
                self.refused.fetch_add(1, Ordering::Relaxed);
                return Err(match fault {
                    f if f == Fault::Busy as u8 => Reject::Busy,
                    f if f == Fault::Closed as u8 => Reject::Closed,
                    _ => Reject::NoRoute,
                });
            }
        }
        let presence = self
            .presence
            .lock()
            .unwrap()
            .upgrade()
            .ok_or(Reject::Closed)?;
        match envelope.kind {
            KIND_PRESENCE_PUT => presence.apply_put(envelope)?,
            KIND_PRESENCE_EVICT => presence.apply_evict(envelope)?,
            KIND_PRESENCE_SYNC => presence.apply_sync(envelope)?,
            _ => return Ok(()),
        }
        envelope.route_applied = true;
        Ok(())
    }

    fn on_tell(&self, envelope: Envelope) {
        if envelope.kind != KIND_CONNECTION_PUSH {
            return;
        }
        let Some(presence) = self.presence.lock().unwrap().upgrade() else {
            return;
        };
        if let (kxed_runtime::fabric::Dest::User(uid), Ok(frame)) =
            (envelope.dest, ClientFrame::decode(&envelope.payload))
        {
            let _ = presence.deliver_local(&uid, frame);
        }
    }

    fn on_ask(
        &self,
        envelope: Envelope,
    ) -> Pin<Box<dyn Future<Output = Result<Bytes, AskHandlerError>> + Send>> {
        Box::pin(async move { Ok(envelope.payload) })
    }
}

pub struct Peer {
    pub fabric: FabricHandle,
    pub presence: Arc<PresenceRuntime>,
    pub mailbox: Arc<Mailbox>,
}

impl Peer {
    pub async fn boot(seed: Option<String>) -> Self {
        let mut config = FabricSettings::with_isolated_ephemeral_ports().unwrap();
        config.placement_quorum = 3;
        config.seeds = seed.into_iter().collect();
        Self::with_config(config).await
    }

    pub async fn with_config(config: FabricSettings) -> Self {
        let mailbox = Arc::new(Mailbox {
            presence: Mutex::new(Weak::new()),
            source: Mutex::new(None),
            fault: AtomicU8::new(Fault::Open as u8),
            refused: AtomicU64::new(0),
        });
        let fabric = FabricHandle::boot(config, mailbox.clone()).await.unwrap();
        let presence = PresenceRuntime::new(fabric.clone()).unwrap();
        *mailbox.presence.lock().unwrap() = Arc::downgrade(&presence);
        Self {
            fabric,
            presence,
            mailbox,
        }
    }
}
