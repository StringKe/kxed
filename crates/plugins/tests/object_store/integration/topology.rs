use crate::in_memory;
use kxed_core::plugin::{Plugin, ProcessLocalProbe};
use kxed_core::testing::PluginHarness;
use kxed_core::{ConfigLoader, ProcessLocalSurface, ProcessTopology};
use kxed_plugins::object_store::{ObjectStoreClient, ObjectStorePlugin};
use std::sync::Arc;

/// 预检与 build 同一判据：只有进程内存存储报 object_store 面，S3 与调用方传入的存储不报。
#[test]
fn only_the_memory_store_reports_a_process_local_surface() {
    let probe = ProcessLocalProbe::new(ConfigLoader::testing().load().unwrap(), Vec::new());
    let surfaces = |plugin: ObjectStorePlugin| {
        plugin
            .process_local_surfaces(&probe)
            .unwrap()
            .into_iter()
            .map(|used| used.surface)
            .collect::<Vec<_>>()
    };
    assert_eq!(surfaces(in_memory()), [ProcessLocalSurface::ObjectStore]);
    assert!(surfaces(ObjectStorePlugin::new()).is_empty());
    let caller = ObjectStoreClient::new(Arc::new(
        kxed_plugins::object_store::object_store::memory::InMemory::new(),
    ));
    assert!(surfaces(ObjectStorePlugin::with_stores(caller)).is_empty());
}

#[tokio::test]
async fn a_memory_store_refuses_a_cluster_unless_acknowledged() {
    let error = PluginHarness::new()
        .plugin(in_memory())
        .topology(ProcessTopology::cluster())
        .boot()
        .await
        .err()
        .expect("a process-local object store must not start in a cluster");
    let message = error.to_string();
    assert!(
        message.contains("fabric.allow_process_local = [\"object_store\"]"),
        "{message}"
    );

    let topology = ProcessTopology::cluster();
    topology.allow_process_local(ProcessLocalSurface::ObjectStore);
    let mut acknowledged = PluginHarness::new()
        .plugin(in_memory())
        .topology(topology)
        .boot()
        .await
        .unwrap();
    assert!(acknowledged.readiness().is_ready());
    acknowledged.shutdown().await.unwrap();
}
