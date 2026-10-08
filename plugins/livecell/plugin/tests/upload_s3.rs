//! 真实 S3 兼容存储上的 `ObjectStoreUploads`：`ObjectStorePlugin` 建连接，经 UploadHandler 写入、读回、签名下载与删除。
//! 需要 `KXED_TEST_S3_ENDPOINT`、`KXED_TEST_S3_BUCKET`、`KXED_TEST_S3_ACCESS_KEY_ID` 与
//! `KXED_TEST_S3_SECRET_ACCESS_KEY`，bucket 须已存在；缺任何一个直接失败。

#![cfg(feature = "upload-object-store")]

use kxed_core::testing::PluginHarness;
use kxed_plugin_livecell::{
    LiveErrorKind, LivecellPlugin, ObjectStoreUploads, UploadCredentials, UploadedFile,
};
use kxed_plugin_object_store::ObjectStorePlugin;
use std::time::Duration;

fn required(name: &str) -> String {
    std::env::var(name).unwrap_or_else(|_| panic!("{name} must be set for the S3 upload round"))
}

#[tokio::test]
#[ignore = "needs an S3-compatible endpoint: set KXED_TEST_S3_ENDPOINT and its credentials"]
async fn upload_s3_round_trips_signs_and_discards() {
    let endpoint = required("KXED_TEST_S3_ENDPOINT");
    let livecell = LivecellPlugin::new().object_store_uploads();
    let runtime = livecell.runtime();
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
        .config_override("livecell.uploads.prefix", "kxed-test")
        .config_override(
            "livecell.uploads.token_key_base64",
            "a2tra2tra2tra2tra2tra2tra2tra2tra2tra2tra2s=",
        )
        .plugin(ObjectStorePlugin::new())
        .plugin(livecell)
        .boot()
        .await
        .expect("boot against the S3 endpoint");
    let uploads = running
        .state::<ObjectStoreUploads>()
        .expect("ObjectStoreUploads in AppState");
    let viewer = kxed_plugin_livecell::Viewer::anonymous();
    let credentials = UploadCredentials {
        page: "0123456789abcdef0123456789abcdef".to_string(),
        connection: "connection".to_string(),
        csrf: "csrf".to_string(),
        revision: 0,
        field: "attachment".to_string(),
        name: "round trip.txt".to_string(),
        content_type: "text/plain".to_string(),
    };
    let stored = runtime
        .upload_via_handler(credentials, b"kxed".to_vec(), &viewer)
        .await
        .expect("upload through the handler");
    assert!(stored.token.starts_with("kxed-test/"), "{}", stored.token);
    assert_eq!(
        uploads.get(&stored.token, &viewer).await.unwrap().as_ref(),
        b"kxed"
    );
    let url = uploads
        .signed_url(&stored.token, &viewer, Duration::from_secs(60))
        .await
        .expect("signed URL");
    assert!(url.contains("X-Amz-Signature="), "{url}");
    discard(&runtime, stored.clone()).await;
    let gone = uploads.get(&stored.token, &viewer).await.unwrap_err();
    assert_eq!(gone.kind(), LiveErrorKind::NotFound);
    running.shutdown().await.unwrap();
}

async fn discard(runtime: &kxed_plugin_livecell::LivecellRuntime, file: UploadedFile) {
    runtime
        .upload_discard(file, &kxed_plugin_livecell::Viewer::anonymous())
        .await
        .expect("discard through the handler");
}
