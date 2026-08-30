use crate::fanout::EventFanout;
use crate::{postcard_bytes, Bytes, Event, EventMetricsSnapshot, Reject};
use kxed_core::plugin::{PluginError, PluginHealth, PluginResult};
use kxed_fabric::{Dest, FabricHandle, TopicId, KIND_EVENT, MAX_PAYLOAD};
use parking_lot::RwLock;
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::{Arc, LazyLock, Weak};

static ACTIVE_EVENT: LazyLock<RwLock<Weak<EventService>>> =
    LazyLock::new(|| RwLock::new(Weak::new()));

pub struct EventService {
    fabric: FabricHandle,
    fanout: EventFanout,
    health: Option<PluginHealth>,
    open: AtomicBool,
}

impl EventService {
    pub(crate) fn new(
        fabric: FabricHandle,
        fanout: EventFanout,
        health: Option<PluginHealth>,
    ) -> Self {
        Self {
            fabric,
            fanout,
            health,
            open: AtomicBool::new(false),
        }
    }

    pub fn is_accepting(&self) -> bool {
        self.open.load(Ordering::Acquire)
            && self.health.as_ref().is_none_or(PluginHealth::is_ready)
            && self.fabric.is_running()
            && self.fabric.is_accepting()
    }

    pub fn emit<E: Event>(&self, event: E) -> Result<(), Reject> {
        self.require_accepting()?;
        let payload = postcard_bytes(&event)?;
        self.emit_encoded(E::IDENTITY, payload)
    }

    #[doc(hidden)]
    pub fn emit_encoded(&self, identity: &'static str, payload: Bytes) -> Result<(), Reject> {
        validate_payload(identity, &payload)?;
        self.require_accepting()?;
        if let Some(subscribers) = self.fanout.snapshot(identity) {
            self.fanout
                .dispatch_snapshot(identity, subscribers, payload.clone());
        }
        self.fabric.tell(
            Dest::Topic(TopicId(Bytes::from_static(identity.as_bytes()))),
            KIND_EVENT,
            payload,
        )
    }

    pub fn accept(&self, identity: &str, payload: Bytes) -> Result<(), Reject> {
        validate_payload(identity, &payload)?;
        self.require_accepting()?;
        self.fanout.dispatch(identity, payload);
        Ok(())
    }

    pub fn metrics(&self) -> EventMetricsSnapshot {
        self.fanout.metrics().snapshot(self.fanout.inflight_bytes())
    }

    pub fn render_metrics(&self) -> String {
        self.fanout.metrics().render(self.fanout.inflight_bytes())
    }

    pub(crate) fn activate(&self) {
        self.open.store(true, Ordering::Release);
    }

    pub(crate) fn deactivate(&self) {
        self.open.store(false, Ordering::Release);
    }

    pub(crate) fn clear(&self) {
        self.fanout.clear();
    }

    fn require_accepting(&self) -> Result<(), Reject> {
        self.is_accepting().then_some(()).ok_or(Reject::Closed)
    }
}

impl Drop for EventService {
    fn drop(&mut self) {
        self.open.store(false, Ordering::Release);
    }
}

pub(crate) fn install_active(service: &Arc<EventService>) -> PluginResult {
    let mut active = ACTIVE_EVENT.write();
    if let Some(current) = active.upgrade() {
        if Arc::ptr_eq(&current, service) {
            return Ok(());
        }
        return Err(PluginError::message(
            "another EventService is already installed in this process",
        ));
    }
    *active = Arc::downgrade(service);
    Ok(())
}

pub(crate) fn clear_active(service: &Arc<EventService>) {
    let mut active = ACTIVE_EVENT.write();
    let owns_slot = active
        .upgrade()
        .is_none_or(|current| Arc::ptr_eq(&current, service));
    if owns_slot {
        *active = Weak::new();
    }
}

pub(crate) fn emit<E: Event>(event: E) -> Result<(), Reject> {
    let service = active_service()?;
    service.emit(event)
}

#[doc(hidden)]
pub fn emit_event(identity: &'static str, payload: Bytes) -> Result<(), Reject> {
    validate_payload(identity, &payload)?;
    let service = active_service()?;
    service.emit_encoded(identity, payload)
}

fn active_service() -> Result<Arc<EventService>, Reject> {
    ACTIVE_EVENT.read().upgrade().ok_or(Reject::Closed)
}

fn validate_payload(identity: &str, payload: &Bytes) -> Result<(), Reject> {
    if identity.is_empty() {
        return Err(Reject::NoRoute);
    }
    if identity.len() > u16::MAX as usize || payload.len() > MAX_PAYLOAD {
        return Err(Reject::TooLarge);
    }
    Ok(())
}
