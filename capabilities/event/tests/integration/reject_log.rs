//! 远端坏帧、版本不匹配与 subscriber 解码拒绝逐条计数，warn 按 identity 与拒绝类别限频。

use crate::log_capture::{Fields, Logs};
use kxed_core::plugin::PluginManager;
use kxed_event::{encode_event_frame, event, on, Bytes, Event, EventPlugin, EventService};
use kxed_fabric::{CountingHandler, FabricHandle};
use std::time::Duration;

const BURST: u64 = 50;
const UNREGISTERED: &str = "reject_log::Unregistered";
const VERSION_WARN: &str = "event frame carries a schema version this process does not serve";
const FRAME_WARN: &str = "event frame was not decodable as a versioned envelope";
const DECODE_WARN: &str = "event subscriber rejected an invalid payload";

#[event]
struct RejectLogProbe {
    value: u64,
}

#[on(RejectLogProbe)]
async fn observe(event: RejectLogProbe) {
    let _ = event.value;
}

#[tokio::test]
async fn remote_reject_bursts_log_once_per_identity_and_kind() {
    let logs = Logs::at(tracing::Level::WARN);
    let _subscriber = tracing::subscriber::set_default(logs.clone());
    kxed_core::testing::pin_callsite_interest();
    let fabric = FabricHandle::local_only(CountingHandler::new()).await;
    let mut manager = PluginManager::new();
    manager.provide(fabric.clone()).unwrap();
    manager.register(EventPlugin::default()).unwrap();
    manager.boot().await.unwrap();
    let service = manager.app_state().require::<EventService>().unwrap();
    let identity = RejectLogProbe::IDENTITY;
    let version = RejectLogProbe::VERSION;
    let invalid_body = Bytes::from(vec![0xFF_u8; 11]);

    for index in 0..BURST {
        let stale = encode_event_frame(identity, version + 1, &invalid_body).unwrap();
        service.accept(identity, stale).unwrap();
        let garbage = Bytes::from_static(b"not an event frame");
        service.accept(identity, garbage.clone()).unwrap();
        service
            .accept(&format!("{UNREGISTERED}{index}"), garbage)
            .unwrap();
        let undecodable = encode_event_frame(identity, version, &invalid_body).unwrap();
        service.accept(identity, undecodable).unwrap();
    }
    tokio::time::timeout(kxed_core::testing::EVENT_LIMIT, async {
        while service.metrics().decode_reject_total < BURST {
            tokio::time::sleep(Duration::from_millis(5)).await;
        }
    })
    .await
    .expect("every undecodable payload reaches the subscriber");
    let metrics = service.metrics();
    assert_eq!(metrics.version_mismatch_total, BURST);
    assert_eq!(metrics.wire_reject_total, 2 * BURST);
    manager.shutdown().await.unwrap();
    fabric.shutdown().await;

    let logged = logs.entries();
    let warned = |message: &str, matches_identity: &dyn Fn(&str) -> bool| {
        logged
            .iter()
            .filter(|fields| {
                field(fields, "message") == message
                    && matches_identity(field(fields, "event_identity"))
            })
            .collect::<Vec<_>>()
    };
    let registered: &dyn Fn(&str) -> bool = &|logged| logged == identity;
    let unregistered: &dyn Fn(&str) -> bool = &|logged| logged.starts_with(UNREGISTERED);
    for (message, matches_identity) in [
        (VERSION_WARN, registered),
        (FRAME_WARN, registered),
        (FRAME_WARN, unregistered),
        (DECODE_WARN, registered),
    ] {
        let entries = warned(message, matches_identity);
        assert_eq!(entries.len(), 1, "{message}: {entries:?}");
        assert_eq!(field(entries[0], "suppressed"), "0", "{entries:?}");
    }
}

fn field<'a>(fields: &'a Fields, name: &str) -> &'a str {
    fields.get(name).map(String::as_str).unwrap_or_default()
}
