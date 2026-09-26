use bytes::Bytes;
use kxed_core::plugin::{LifecyclePhase, PluginManager};
use kxed_fabric::{
    AskHandlerError, CountingHandler, Envelope, FabricConfig, FabricHandle, InboundMode,
    MailboxHandler, Reject, Uid, KIND_PRESENCE_SYNC,
};
use kxed_presence::{PresencePlugin, PresenceService, PresenceStartError};
use std::future::Future;
use std::pin::Pin;
use std::sync::Arc;
use std::time::{Duration, Instant};

#[tokio::test]
async fn public_plugin_owns_service_and_shutdown() {
    let fabric = FabricHandle::local_only(CountingHandler::new()).await;
    let mut manager = PluginManager::new();
    manager.provide(fabric.clone()).unwrap();
    manager.register(PresencePlugin::new()).unwrap();
    manager.boot().await.unwrap();

    assert_eq!(manager.lifecycle().phase(), LifecyclePhase::Ready);
    let service = manager.app_state().require::<PresenceService>().unwrap();
    assert_eq!(service.runtime().fabric.local_id(), fabric.local_id());

    manager.shutdown().await.unwrap();
    assert_eq!(manager.lifecycle().phase(), LifecyclePhase::Stopped);
    assert_eq!(
        service
            .runtime()
            .push_bytes(&Uid(Bytes::from_static(b"closed")), Bytes::new()),
        Err(Reject::Closed)
    );
    fabric.shutdown().await;
}

#[tokio::test]
async fn a_second_manager_on_the_same_fabric_fails_its_boot_with_a_typed_reason() {
    let fabric = FabricHandle::local_only(CountingHandler::new()).await;
    let mut first = PluginManager::new();
    first.provide(fabric.clone()).unwrap();
    first.register(PresencePlugin::new()).unwrap();
    first.boot().await.unwrap();
    first.shutdown().await.unwrap();

    let mut second = PluginManager::new();
    second.provide(fabric.clone()).unwrap();
    second.register(PresencePlugin::new()).unwrap();
    let error = second.boot().await.unwrap_err().to_string();
    fabric.shutdown().await;
    assert!(
        error.contains(&PresenceStartError::FabricInUse.to_string()),
        "{error}"
    );
}

struct BusyPresenceMailbox;

impl MailboxHandler for BusyPresenceMailbox {
    fn admit(&self, _mode: InboundMode, envelope: &Envelope) -> Result<(), Reject> {
        if envelope.kind == KIND_PRESENCE_SYNC {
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

#[tokio::test(flavor = "multi_thread", worker_threads = 4)]
async fn a_busy_peer_cannot_stretch_presence_drain_past_its_own_limit() {
    let peer = FabricHandle::boot(
        FabricConfig::with_ephemeral_ports().unwrap(),
        Arc::new(BusyPresenceMailbox),
    )
    .await
    .unwrap();
    let mut config = FabricConfig::with_ephemeral_ports().unwrap();
    config.seeds = vec![peer.gossip_advertise().unwrap().to_string()];
    config.placement_quorum = 2;
    let fabric = FabricHandle::boot(config, CountingHandler::new())
        .await
        .unwrap();
    tokio::time::timeout(Duration::from_secs(10), async {
        while fabric.session_count() != 1 || fabric.live_nodes().len() != 2 {
            tokio::time::sleep(Duration::from_millis(10)).await;
        }
    })
    .await
    .expect("Fabric pair did not converge");

    let mut manager = PluginManager::new();
    manager.provide(fabric.clone()).unwrap();
    manager.register(PresencePlugin::new()).unwrap();
    manager.boot().await.unwrap();

    let started = Instant::now();
    let _ = manager.shutdown().await;
    let elapsed = started.elapsed();
    assert!(
        elapsed < Duration::from_secs(6),
        "presence drain consumed the whole lifecycle budget: {elapsed:?}"
    );

    fabric.shutdown().await;
    peer.shutdown().await;
}
