use super::*;
use parking_lot::RwLock;

pub(super) struct NetworkMailbox {
    presence: RwLock<Weak<PresenceRuntime>>,
    drop_evict: AtomicBool,
    sync_begins: AtomicU64,
}

impl NetworkMailbox {
    fn new() -> Arc<Self> {
        Arc::new(Self {
            presence: RwLock::new(Weak::new()),
            drop_evict: AtomicBool::new(false),
            sync_begins: AtomicU64::new(0),
        })
    }

    fn set_presence(&self, presence: &Arc<PresenceRuntime>) {
        *self.presence.write() = Arc::downgrade(presence);
    }

    pub(super) fn drop_next_evict(&self) {
        self.drop_evict.store(true, Ordering::Release);
    }

    pub(super) fn sync_begins(&self) -> u64 {
        self.sync_begins.load(Ordering::Acquire)
    }
}

impl MailboxHandler for NetworkMailbox {
    fn admit(&self, _mode: InboundMode, envelope: &Envelope) -> Result<(), Reject> {
        if envelope.kind != KIND_CONNECTION_PUSH {
            return Ok(());
        }
        let Dest::User(uid) = &envelope.dest else {
            return Err(Reject::NoRoute);
        };
        self.presence
            .read()
            .upgrade()
            .ok_or(Reject::Closed)?
            .validate_local_delivery(uid)
    }

    fn on_tell(&self, envelope: Envelope) {
        let Some(presence) = self.presence.read().upgrade() else {
            return;
        };
        match envelope.kind {
            KIND_PRESENCE_PUT => presence.apply_put(&envelope).expect("valid Presence Put"),
            KIND_PRESENCE_EVICT => {
                if !self.drop_evict.swap(false, Ordering::AcqRel) {
                    presence
                        .apply_evict(&envelope)
                        .expect("valid Presence Evict");
                }
            }
            KIND_PRESENCE_SYNC => {
                if matches!(
                    postcard::from_bytes::<SyncFrame>(&envelope.payload),
                    Ok(SyncFrame::Begin { .. })
                ) {
                    self.sync_begins.fetch_add(1, Ordering::Relaxed);
                }
                presence.apply_sync(&envelope).expect("valid Presence Sync");
            }
            KIND_CONNECTION_PUSH => {
                if let (Dest::User(uid), Ok(frame)) =
                    (&envelope.dest, ClientFrame::decode(&envelope.payload))
                {
                    let _ = presence.deliver_local(uid, frame);
                }
            }
            _ => {}
        }
    }

    fn on_ask(
        &self,
        envelope: Envelope,
    ) -> std::pin::Pin<Box<dyn std::future::Future<Output = Result<Bytes, AskHandlerError>> + Send>>
    {
        Box::pin(async move { Ok(envelope.payload) })
    }
}

pub(super) async fn boot_network_presence(
    config: FabricConfig,
) -> (FabricHandle, Arc<PresenceRuntime>, Arc<NetworkMailbox>) {
    let mailbox = NetworkMailbox::new();
    let fabric = FabricHandle::boot(config, mailbox.clone()).await.unwrap();
    let presence = PresenceRuntime::new(fabric.clone());
    mailbox.set_presence(&presence);
    (fabric, presence, mailbox)
}
