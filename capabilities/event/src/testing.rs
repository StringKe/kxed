use crate::fanout::EventFanout;
use crate::metrics::EventMetrics;
use crate::EventService;
use kxed_core::plugin::AppState;
use kxed_core::AppCtx;
use kxed_fabric::FabricHandle;
use std::sync::Arc;

pub fn empty_service(fabric: FabricHandle) -> Arc<EventService> {
    let metrics = Arc::new(EventMetrics::default());
    let (fanout, runners) = EventFanout::from_handlers(
        std::iter::empty(),
        metrics,
        AppCtx::new(AppState::default()),
    );
    debug_assert!(runners.is_empty());
    let service = Arc::new(EventService::new(fabric, fanout, None));
    service.activate();
    service
}
