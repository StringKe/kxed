//! 真实 S3 兼容存储上的 `ObjectStorePlugin`：readiness 探测、写入、读回与删除。
//! 需要 `KXED_TEST_S3_ENDPOINT`、`KXED_TEST_S3_BUCKET`、`KXED_TEST_S3_ACCESS_KEY_ID` 与
//! `KXED_TEST_S3_SECRET_ACCESS_KEY`，bucket 须已存在；缺任何一个直接失败。

use kxed_core::testing::PluginHarness;
use kxed_plugin_object_store::object_store::path::Path;
use kxed_plugin_object_store::{ObjectStorePlugin, ObjectStores};

fn required(name: &str) -> String {
    std::env::var(name)
        .unwrap_or_else(|_| panic!("{name} must be set for the S3 object store round"))
}

#[tokio::test]
#[ignore = "needs an S3-compatible endpoint: set KXED_TEST_S3_ENDPOINT and its credentials"]
async fn the_plugin_probes_the_bucket_and_round_trips_objects() {
    let endpoint = required("KXED_TEST_S3_ENDPOINT");
    let mut running = PluginHarness::new()
        .config_override("object_store.s3.endpoint", endpoint.as_str())
        .config_override("object_store.s3.bucket", required("KXED_TEST_S3_BUCKET"))
        .config_override(
            "object_store.s3.access_key_id",
            required("KXED_TEST_S3_ACCESS_KEY_ID"),
        )
        .config_override(
            "object_store.s3.secret_access_key",
            required("KXED_TEST_S3_SECRET_ACCESS_KEY"),
        )
        .config_override(
            "object_store.s3.allow_http",
            endpoint.starts_with("http://"),
        )
        .plugin(ObjectStorePlugin::new())
        .boot()
        .await
        .expect("the readiness probe reaches the bucket");
    assert!(running.readiness().is_ready());
    let stores = running.state::<ObjectStores>().unwrap();
    assert!(stores.signer().is_some());
    let path = Path::from("kxed-test/object-store/round-trip.txt");
    stores.put(&path, "kxed").await.unwrap();
    assert_eq!(stores.get(&path).await.unwrap().as_ref(), b"kxed");
    stores.delete(&path).await.unwrap();
    assert!(stores.get(&path).await.unwrap_err().is_not_found());
    running.shutdown().await.unwrap();

    let wrong = PluginHarness::new()
        .config_override("object_store.s3.endpoint", endpoint.as_str())
        .config_override(
            "object_store.s3.bucket",
            "kxed-test-bucket-that-does-not-exist",
        )
        .config_override(
            "object_store.s3.access_key_id",
            required("KXED_TEST_S3_ACCESS_KEY_ID"),
        )
        .config_override(
            "object_store.s3.secret_access_key",
            required("KXED_TEST_S3_SECRET_ACCESS_KEY"),
        )
        .config_override(
            "object_store.s3.allow_http",
            endpoint.starts_with("http://"),
        )
        .plugin(ObjectStorePlugin::new())
        .boot()
        .await;
    assert!(wrong.is_err(), "a missing bucket fails the readiness probe");
}
