use kxed_core::testing::PluginHarness;
use kxed_plugin_object_store::object_store::path::Path;
use kxed_plugin_object_store::object_store::signer::Method;
use kxed_plugin_object_store::{ObjectStoreError, ObjectStorePlugin, ObjectStores};
use object_store::local::LocalFileSystem;
use std::sync::Arc;
use std::time::Duration;

#[tokio::test]
async fn a_local_directory_store_round_trips_through_the_plugin() {
    let directory = tempfile::tempdir().unwrap();
    let local = LocalFileSystem::new_with_prefix(directory.path()).unwrap();
    let mut running = PluginHarness::new()
        .plugin(ObjectStorePlugin::with_stores(ObjectStores::new(Arc::new(
            local,
        ))))
        .boot()
        .await
        .unwrap();
    assert!(running.status::<ObjectStorePlugin>().unwrap().ready);
    let stores = running
        .state::<ObjectStores>()
        .expect("the plugin publishes ObjectStores");

    let small = Path::from("exports/report.csv");
    stores.put(&small, "0123456789").await.unwrap();
    assert_eq!(stores.get(&small).await.unwrap().as_ref(), b"0123456789");
    assert!(directory.path().join("exports/report.csv").is_file());
    let mut reader = stores.reader(&small).await.unwrap().with_chunk_size(4);
    let mut read = Vec::new();
    while let Some(chunk) = reader.next_chunk().await.unwrap() {
        read.extend_from_slice(&chunk);
    }
    assert_eq!(read, b"0123456789");

    let large = Path::from("exports/large.bin");
    let mut writer = stores.writer(&large).await.unwrap();
    for part in ["alpha-", "beta-", "gamma"] {
        writer.write(part.into()).await.unwrap();
    }
    writer.finish().await.unwrap();
    assert_eq!(
        stores.get(&large).await.unwrap().as_ref(),
        b"alpha-beta-gamma"
    );

    let unsigned = stores
        .signed_url(Method::GET, &small, Duration::from_secs(60))
        .await
        .unwrap_err();
    assert!(
        matches!(unsigned, ObjectStoreError::Unsigned),
        "{unsigned:?}"
    );
    running.shutdown().await.unwrap();
}
