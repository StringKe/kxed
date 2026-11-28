use bytes::Bytes;
use kxed_runtime::fabric::{
    AskHandlerError, CountingHandler, Envelope, FabricHandle, FabricSettings, InboundMode,
    MailboxHandler, Reject, KIND_PRESENCE_SYNC,
};
use kxed_runtime::presence::PresenceRuntime;
use std::future::Future;
use std::pin::Pin;
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::Arc;
use std::time::Duration;

#[derive(Default)]
struct SyncGate {
    busy: AtomicBool,
}

impl MailboxHandler for SyncGate {
    fn admit(&self, _mode: InboundMode, envelope: &Envelope) -> Result<(), Reject> {
        if envelope.kind == KIND_PRESENCE_SYNC && self.busy.load(Ordering::Acquire) {
            return Err(Reject::Busy);
        }
        Ok(())
    }

    fn on_tell(&self, _envelope: Envelope) {}

    fn on_ask(
        &self,
        envelope: Envelope,
    ) -> Pin<Box<dyn Future<Output = Result<Bytes, AskHandlerError>> + Send>> {
        Box::pin(async move { Ok(envelope.payload) })
    }
}

fn metric(presence: &PresenceRuntime, series: &str) -> u64 {
    presence
        .render_metrics()
        .lines()
        .find_map(|line| line.strip_prefix(series)?.strip_prefix(' ')?.parse().ok())
        .unwrap_or_else(|| panic!("missing series {series}"))
}

async fn wait_for(presence: &PresenceRuntime, series: &str, done: impl Fn(u64) -> bool) {
    tokio::time::timeout(kxed_core::testing::EVENT_LIMIT, async {
        while !done(metric(presence, series)) {
            tokio::time::sleep(Duration::from_millis(20)).await;
        }
    })
    .await
    .unwrap_or_else(|_| panic!("{series} stayed at {}", metric(presence, series)));
}

#[tokio::test(flavor = "multi_thread", worker_threads = 4)]
async fn a_peer_rejecting_snapshot_sync_is_counted_by_reason_until_it_recovers() {
    let gate = Arc::new(SyncGate::default());
    gate.busy.store(true, Ordering::Release);
    let peer = FabricHandle::boot(
        FabricSettings::with_isolated_ephemeral_ports().unwrap(),
        gate.clone(),
    )
    .await
    .unwrap();
    let mut config = FabricSettings::with_isolated_ephemeral_ports().unwrap();
    config.seeds = vec![peer.gossip_advertise().unwrap().to_string()];
    config.placement_quorum = 2;
    let fabric = FabricHandle::boot(config, CountingHandler::new())
        .await
        .unwrap();
    tokio::time::timeout(kxed_core::testing::EVENT_LIMIT, async {
        while fabric.session_count() != 1 || fabric.live_nodes().len() != 2 {
            tokio::time::sleep(Duration::from_millis(10)).await;
        }
    })
    .await
    .expect("Fabric pair did not converge");
    let presence = PresenceRuntime::new(fabric.clone()).unwrap();

    wait_for(
        &presence,
        "kxed_presence_sync_failure_total{reason=\"busy\"}",
        |value| value >= 1,
    )
    .await;
    let failing = metric(&presence, "kxed_presence_sync_failing_peers");
    let completed_while_busy = metric(&presence, "kxed_presence_sync_complete_total");
    gate.busy.store(false, Ordering::Release);
    wait_for(&presence, "kxed_presence_sync_failing_peers", |value| {
        value == 0
    })
    .await;
    let completed = metric(&presence, "kxed_presence_sync_complete_total");
    let timeouts = metric(
        &presence,
        "kxed_presence_sync_failure_total{reason=\"timeout\"}",
    );
    let encode = metric(
        &presence,
        "kxed_presence_sync_failure_total{reason=\"encode\"}",
    );

    presence.shutdown().await.unwrap();
    fabric.shutdown().await;
    peer.shutdown().await;
    assert_eq!(failing, 1);
    assert_eq!(completed_while_busy, 0);
    assert!(completed >= 1, "recovered sync was not counted");
    assert_eq!(timeouts, 0);
    assert_eq!(encode, 0);
}
