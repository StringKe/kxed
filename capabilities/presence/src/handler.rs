use crate::runtime::PresenceRuntime;
use bytes::Bytes;
use kxed_fabric::{
    AskHandlerError, Envelope, InboundMode, MailboxHandler, Reject, KIND_PRESENCE_EVICT,
    KIND_PRESENCE_PUT, KIND_PRESENCE_SYNC,
};
use std::sync::Arc;

pub struct PresenceHandler {
    pub presence: Arc<PresenceRuntime>,
    inner: Arc<dyn MailboxHandler>,
}

impl PresenceHandler {
    pub fn wrap(presence: Arc<PresenceRuntime>, inner: Arc<dyn MailboxHandler>) -> Arc<Self> {
        Arc::new(Self { presence, inner })
    }
}

impl MailboxHandler for PresenceHandler {
    fn admit(&self, mode: InboundMode, env: &Envelope) -> Result<(), Reject> {
        match env.kind {
            KIND_PRESENCE_PUT => self.presence.validate_put(env),
            KIND_PRESENCE_EVICT => self.presence.validate_evict(env),
            KIND_PRESENCE_SYNC => self.presence.validate_sync(env),
            _ => self.inner.admit(mode, env),
        }
    }

    fn admit_envelope(&self, mode: InboundMode, env: &mut Envelope) -> Result<(), Reject> {
        if matches!(mode, InboundMode::RemoteTell) {
            let applied = match env.kind {
                KIND_PRESENCE_PUT => self.presence.apply_put(env),
                KIND_PRESENCE_EVICT => self.presence.apply_evict(env),
                KIND_PRESENCE_SYNC => self.presence.apply_sync(env),
                _ => return self.inner.admit_envelope(mode, env),
            };
            applied?;
            env.route_applied = true;
            return Ok(());
        }
        self.admit(mode, env)
    }

    fn on_tell(&self, env: Envelope) {
        if let Err(reject) = self.route_tell(env) {
            tracing::warn!(?reject, "Presence route rejected accepted Tell");
        }
    }

    fn route_tell(&self, env: Envelope) -> Result<(), Reject> {
        match env.kind {
            KIND_PRESENCE_PUT | KIND_PRESENCE_EVICT | KIND_PRESENCE_SYNC if env.route_applied => {
                Ok(())
            }
            KIND_PRESENCE_PUT => self.presence.apply_put(&env),
            KIND_PRESENCE_EVICT => self.presence.apply_evict(&env),
            KIND_PRESENCE_SYNC => self.presence.apply_sync(&env),
            _ => self.inner.route_tell(env),
        }
    }
    fn on_ask(
        &self,
        env: Envelope,
    ) -> std::pin::Pin<Box<dyn std::future::Future<Output = Result<Bytes, AskHandlerError>> + Send>>
    {
        self.inner.on_ask(env)
    }
}
