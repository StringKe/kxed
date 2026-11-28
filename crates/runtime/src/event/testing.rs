use crate::event::fanout::EventFanout;
use crate::event::metrics::EventMetrics;
use crate::event::EventService;
use crate::event::{Bytes, Reject};
use crate::fabric::FabricHandle;
use kxed_core::plugin::AppState;
use kxed_core::AppCtx;
use std::sync::{Arc, PoisonError, RwLock};

/// 收到发布成功的 Event 名（`Event::NAME`）与 CBOR 编码的 payload，`kxed::testing::TestApp` 据此断言本进程发了什么。
pub type EmissionRecorder = Arc<dyn Fn(&'static str, &Bytes) + Send + Sync>;

static RECORDER: RwLock<Option<EmissionRecorder>> = RwLock::new(None);

/// 装上本进程的记录器，`None` 卸下；同一时刻只有一个，后装的替换先装的。
pub fn record_emissions(recorder: Option<EmissionRecorder>) {
    *RECORDER.write().unwrap_or_else(PoisonError::into_inner) = recorder;
}

pub(crate) fn emitted(name: &'static str, payload: &Bytes, outcome: &Result<(), Reject>) {
    if outcome.is_err() {
        return;
    }
    let recorder = RECORDER
        .read()
        .unwrap_or_else(PoisonError::into_inner)
        .clone();
    if let Some(recorder) = recorder {
        recorder(name, payload);
    }
}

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
