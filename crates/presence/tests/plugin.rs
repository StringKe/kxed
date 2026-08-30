use bytes::Bytes;
use kxed_core::plugin::{LifecyclePhase, PluginManager};
use kxed_fabric::{CountingHandler, FabricHandle, Reject, Uid};
use kxed_presence::{PresencePlugin, PresenceService};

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
