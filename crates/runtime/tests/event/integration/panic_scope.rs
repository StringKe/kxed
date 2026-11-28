//! Event handler 的 panic 由 capability 兜住并计数：payload 不经进程 panic hook 外泄，ERROR 日志只带源码位置。

use crate::log_capture::Logs;
use kxed_core::plugin::PluginManager;
use kxed_runtime::event::{event, on, Event, EventPlugin, EventService};
use kxed_runtime::fabric::{CountingHandler, FabricHandle};
use std::sync::{Mutex, PoisonError};
use std::time::Duration;

const PANIC_SENTINEL: &str = "private-event-panic-sentinel";

static HOOK_PAYLOADS: Mutex<Vec<String>> = Mutex::new(Vec::new());

#[event]
struct ScopedPanicEvent {
    fuse: bool,
}

#[on(ScopedPanicEvent)]
async fn detonate(event: ScopedPanicEvent) {
    if event.fuse {
        panic!("{PANIC_SENTINEL}");
    }
}

/// 模拟应用在框架之前安装的 hook：框架兜住的 handler panic 不应再带着 payload 到达这里。
fn record_hook_payloads() {
    let previous = std::panic::take_hook();
    std::panic::set_hook(Box::new(move |info| {
        let payload = info.payload_as_str().unwrap_or_default().to_owned();
        HOOK_PAYLOADS
            .lock()
            .unwrap_or_else(PoisonError::into_inner)
            .push(payload);
        previous(info);
    }));
    kxed_core::install_handler_panic_hook();
}

#[tokio::test]
async fn event_handler_panic_payload_stays_off_the_process_hook_and_logs_its_location() {
    record_hook_payloads();
    let logs = Logs::at(tracing::Level::ERROR);
    let _subscriber = tracing::subscriber::set_default(logs.clone());
    kxed_core::testing::pin_callsite_interest();
    let fabric = FabricHandle::local_only(CountingHandler::new()).await;
    let mut manager = PluginManager::new();
    manager.provide(fabric.clone()).unwrap();
    manager.register(EventPlugin::default()).unwrap();
    manager.boot().await.unwrap();
    let service = manager.app_state().require::<EventService>().unwrap();

    service.emit(ScopedPanicEvent { fuse: true }).unwrap();
    tokio::time::timeout(kxed_core::testing::EVENT_LIMIT, async {
        while service.metrics_snapshot().panic_total == 0 {
            tokio::time::sleep(Duration::from_millis(5)).await;
        }
    })
    .await
    .expect("the Event panic is counted");
    manager.shutdown().await.unwrap();
    fabric.shutdown().await;

    let logged = logs.entries();
    let panicked = logged
        .iter()
        .find(|fields| fields.get("message").map(String::as_str) == Some("Event handler panicked"))
        .unwrap_or_else(|| panic!("no Event panic log in {logged:?}"));
    assert_eq!(panicked["event_name"], ScopedPanicEvent::NAME);
    let location = panicked.get("location").expect("panic location is logged");
    assert!(location.contains("panic_scope.rs"), "{panicked:?}");
    assert!(!format!("{logged:?}").contains(PANIC_SENTINEL));
    let payloads = HOOK_PAYLOADS.lock().unwrap_or_else(PoisonError::into_inner);
    assert!(
        payloads
            .iter()
            .all(|payload| !payload.contains(PANIC_SENTINEL)),
        "Event handler panic payload reached the process panic hook: {payloads:?}"
    );
}
