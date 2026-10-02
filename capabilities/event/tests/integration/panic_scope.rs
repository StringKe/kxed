//! Event handler 的 panic 由 capability 兜住并计数：payload 不经进程 panic hook 外泄，ERROR 日志只带源码位置。

use kxed_core::plugin::PluginManager;
use kxed_event::{event, on, Event, EventPlugin, EventService};
use kxed_fabric::{CountingHandler, FabricHandle};
use std::collections::BTreeMap;
use std::sync::{Arc, Mutex, PoisonError};
use std::time::Duration;
use tracing::field::{Field, Visit};
use tracing::span::{Attributes, Id, Record};
use tracing::{Metadata, Subscriber};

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

type Fields = BTreeMap<String, String>;

#[derive(Clone, Default)]
struct Logs(Arc<Mutex<Vec<Fields>>>);

struct Visitor(Fields);

impl Visit for Visitor {
    fn record_debug(&mut self, field: &Field, value: &dyn std::fmt::Debug) {
        self.0.insert(field.name().into(), format!("{value:?}"));
    }

    fn record_str(&mut self, field: &Field, value: &str) {
        self.0.insert(field.name().into(), value.into());
    }
}

impl Subscriber for Logs {
    fn enabled(&self, metadata: &Metadata<'_>) -> bool {
        metadata.target().starts_with("kxed_event") && *metadata.level() == tracing::Level::ERROR
    }

    fn event(&self, event: &tracing::Event<'_>) {
        let mut visitor = Visitor(Fields::new());
        event.record(&mut visitor);
        self.0.lock().unwrap().push(visitor.0);
    }

    fn new_span(&self, _: &Attributes<'_>) -> Id {
        Id::from_u64(1)
    }

    fn record(&self, _: &Id, _: &Record<'_>) {}

    fn record_follows_from(&self, _: &Id, _: &Id) {}

    fn enter(&self, _: &Id) {}

    fn exit(&self, _: &Id) {}
}

#[tokio::test]
async fn event_handler_panic_payload_stays_off_the_process_hook_and_logs_its_location() {
    record_hook_payloads();
    let logs = Logs::default();
    let _subscriber = tracing::subscriber::set_default(logs.clone());
    kxed_core::testing::pin_callsite_interest();
    let fabric = FabricHandle::local_only(CountingHandler::new()).await;
    let mut manager = PluginManager::new();
    manager.provide(fabric.clone()).unwrap();
    manager.register(EventPlugin::default()).unwrap();
    manager.boot().await.unwrap();
    let service = manager.app_state().require::<EventService>().unwrap();

    ScopedPanicEvent { fuse: true }.emit().unwrap();
    tokio::time::timeout(Duration::from_secs(5), async {
        while service.metrics().panic_total == 0 {
            tokio::time::sleep(Duration::from_millis(5)).await;
        }
    })
    .await
    .expect("the Event panic is counted");
    manager.shutdown().await.unwrap();
    fabric.shutdown().await;

    let logged = logs.0.lock().unwrap().clone();
    let panicked = logged
        .iter()
        .find(|fields| fields.get("message").map(String::as_str) == Some("Event handler panicked"))
        .unwrap_or_else(|| panic!("no Event panic log in {logged:?}"));
    assert_eq!(panicked["event_identity"], ScopedPanicEvent::IDENTITY);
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
