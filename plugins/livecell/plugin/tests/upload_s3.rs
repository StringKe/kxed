//! 真实 S3 兼容存储上的 `ObjectStoreUploads`：经 UploadHandler 写入、读回、签名下载与删除。
//! 需要 `KXED_TEST_S3_ENDPOINT`、`KXED_TEST_S3_BUCKET`、`KXED_TEST_S3_ACCESS_KEY_ID` 与
//! `KXED_TEST_S3_SECRET_ACCESS_KEY`，bucket 须已存在；缺任何一个直接失败。

#![cfg(feature = "upload-object-store")]

use kxed_core::ConfigLoader;
use kxed_plugin_livecell::{
    LiveErrorKind, LivecellPlugin, ObjectStoreUploads, S3UploadSettings, UploadCredentials,
    UploadedFile,
};
use std::time::Duration;

fn required(name: &str) -> String {
    std::env::var(name).unwrap_or_else(|_| panic!("{name} must be set for the S3 upload round"))
}

fn settings() -> std::sync::Arc<S3UploadSettings> {
    let endpoint = required("KXED_TEST_S3_ENDPOINT");
    ConfigLoader::testing()
        .with_override("livecell.uploads.s3.endpoint", endpoint.as_str())
        .and_then(|loader| {
            loader.with_override(
                "livecell.uploads.s3.bucket",
                required("KXED_TEST_S3_BUCKET"),
            )
        })
        .and_then(|loader| {
            loader.with_override(
                "livecell.uploads.s3.access_key_id",
                required("KXED_TEST_S3_ACCESS_KEY_ID"),
            )
        })
        .and_then(|loader| {
            loader.with_override(
                "livecell.uploads.s3.secret_access_key",
                required("KXED_TEST_S3_SECRET_ACCESS_KEY"),
            )
        })
        .and_then(|loader| {
            loader.with_override(
                "livecell.uploads.s3.allow_http",
                endpoint.starts_with("http://"),
            )
        })
        .and_then(|loader| loader.with_override("livecell.uploads.s3.prefix", "kxed-test"))
        .and_then(|loader| loader.load())
        .and_then(|repository| repository.section::<S3UploadSettings>())
        .expect("S3 upload settings")
}

#[tokio::test]
#[ignore = "needs an S3-compatible endpoint: set KXED_TEST_S3_ENDPOINT and its credentials"]
async fn upload_s3_round_trips_signs_and_discards() {
    let uploads = ObjectStoreUploads::s3(&settings()).expect("S3 client");
    let livecell = LivecellPlugin::new().upload_handler(uploads.handler());
    let runtime = livecell.runtime();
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
    assert_eq!(uploads.get(&stored.token).await.unwrap().as_ref(), b"kxed");
    let url = uploads
        .signed_url(&stored.token, Duration::from_secs(60))
        .await
        .expect("signed URL");
    assert!(url.contains("X-Amz-Signature="), "{url}");
    discard(&runtime, stored.clone()).await;
    let gone = uploads.get(&stored.token).await.unwrap_err();
    assert_eq!(gone.kind(), LiveErrorKind::NotFound);
}

async fn discard(runtime: &kxed_plugin_livecell::LivecellRuntime, file: UploadedFile) {
    runtime
        .upload_discard(file, &kxed_plugin_livecell::Viewer::anonymous())
        .await
        .expect("discard through the handler");
}
