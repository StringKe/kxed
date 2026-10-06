use super::*;
use kxed_core::{ConfigError, ConfigLoader};
use kxed_livecell::LiveErrorKind;
use object_store::memory::InMemory;
use serde_json::json;

fn uploads() -> ObjectStoreUploads {
    ObjectStoreUploads::new(Arc::new(InMemory::new()), "uploads").unwrap()
}

fn request(name: &str, bytes: &[u8]) -> UploadRequest {
    UploadRequest {
        page: "0123456789abcdef0123456789abcdef".to_string(),
        field: "attachment".to_string(),
        name: name.to_string(),
        content_type: "application/pdf".to_string(),
        bytes: bytes.to_vec(),
        viewer: Viewer::anonymous(),
    }
}

#[tokio::test]
async fn an_upload_reads_back_from_its_token_under_the_prefix() {
    let uploads = uploads();
    let file = uploads
        .put(request("Q3 report.pdf", b"%PDF"))
        .await
        .unwrap();
    assert_eq!(file.size, 4);
    assert_eq!(file.name, "Q3 report.pdf");
    let token = file.token.as_str();
    assert!(
        token.starts_with("uploads/0123456789abcdef0123456789abcdef/"),
        "{token}"
    );
    assert!(token.ends_with("-Q3_report.pdf"), "{token}");
    assert_eq!(
        uploads.get(token).await.unwrap(),
        Bytes::from_static(b"%PDF")
    );
    assert_eq!(
        uploads.handler().declared_locality(),
        UploadLocality::Shared
    );
}

#[tokio::test]
async fn names_and_tokens_cannot_leave_the_prefix() {
    let uploads = uploads();
    let file = uploads
        .put(request("../../etc/passwd", b"x"))
        .await
        .unwrap();
    let segments: Vec<_> = file.token.split('/').collect();
    assert_eq!(segments.len(), 3, "{}", file.token);
    assert!(!segments.contains(&".."), "{}", file.token);
    for token in [
        "uploads/../secrets/key",
        "uploads/./x",
        "other/file",
        "uploads",
        "",
        "/etc/passwd",
        "uploads//x",
    ] {
        let error = uploads.get(token).await.unwrap_err();
        assert_eq!(error.kind(), LiveErrorKind::NotFound, "{token}");
    }
    assert_eq!(sanitize("..."), "file");
    assert_eq!(sanitize(".env"), "env");
    assert_eq!(sanitize(&"a".repeat(500)).len(), MAX_NAME_CHARS);
}

#[tokio::test]
async fn discard_removes_the_object_and_tolerates_a_second_call() {
    let uploads = uploads();
    let file = uploads.put(request("a.txt", b"a")).await.unwrap();
    let token = file.token.clone();
    uploads
        .discard(file.clone(), Viewer::anonymous())
        .await
        .unwrap();
    let gone = uploads.get(&token).await.unwrap_err();
    assert_eq!(gone.kind(), LiveErrorKind::NotFound);
    uploads.discard(file, Viewer::anonymous()).await.unwrap();
}

#[tokio::test]
async fn timeouts_and_server_failures_are_unavailable_and_the_rest_is_final() {
    let short = uploads().with_timeout(Duration::from_millis(10));
    let stalled = short
        .bounded(std::future::pending::<object_store::Result<()>>())
        .await
        .unwrap_err();
    assert_eq!(stalled.kind(), LiveErrorKind::Unavailable);
    let generic = object_store::Error::Generic {
        store: "S3",
        source: "HTTP 503 Service Unavailable".into(),
    };
    assert_eq!(store_error(generic).kind(), LiveErrorKind::Unavailable);
    let missing = object_store::Error::NotFound {
        path: "uploads/x".to_string(),
        source: "404".into(),
    };
    assert_eq!(store_error(missing).kind(), LiveErrorKind::NotFound);
    let denied = object_store::Error::PermissionDenied {
        path: "uploads/x".to_string(),
        source: "403".into(),
    };
    assert_eq!(store_error(denied).kind(), LiveErrorKind::Internal);
    let unsigned = uploads()
        .signed_url("uploads/p/x", Duration::from_secs(60))
        .await
        .unwrap_err();
    assert_eq!(unsigned.kind(), LiveErrorKind::Internal);
}

fn in_memory_stores() -> kxed_plugin_object_store::ObjectStorePlugin {
    let stores = kxed_plugin_object_store::ObjectStores::new(Arc::new(InMemory::new()));
    kxed_plugin_object_store::ObjectStorePlugin::with_stores(stores)
}

#[tokio::test]
async fn the_plugin_switch_installs_a_shared_handler_over_the_object_store_plugin() {
    use crate::LivecellPlugin;
    use kxed_core::testing::PluginHarness;
    let livecell = LivecellPlugin::new().object_store_uploads();
    let runtime = livecell.runtime();
    let mut running = PluginHarness::new()
        .config_override("livecell.uploads.prefix", "media")
        .config_override("livecell.uploads.timeout", "2s")
        .plugin(in_memory_stores())
        .plugin(livecell)
        .boot()
        .await
        .unwrap();
    assert_eq!(runtime.upload_locality(), Some(UploadLocality::Shared));
    let uploads = running.state::<ObjectStoreUploads>().unwrap();
    let file = uploads.put(request("a.txt", b"a")).await.unwrap();
    assert!(file.token.starts_with("media/"), "{}", file.token);
    assert_eq!(uploads.timeout, Duration::from_secs(2));
    running.shutdown().await.unwrap();
}

#[tokio::test]
async fn object_store_uploads_fail_startup_without_the_object_store_plugin() {
    use crate::LivecellPlugin;
    use kxed_core::testing::PluginHarness;
    let error = PluginHarness::new()
        .plugin(LivecellPlugin::new().object_store_uploads())
        .boot()
        .await
        .err()
        .expect("the capability has no provider");
    assert!(
        error.to_string().contains("ObjectStoreCapability"),
        "{error}"
    );
}

#[tokio::test]
async fn an_invalid_prefix_fails_the_build() {
    use crate::LivecellPlugin;
    use kxed_core::testing::PluginHarness;
    let error = PluginHarness::new()
        .config_override("livecell.uploads.prefix", "../escape")
        .plugin(in_memory_stores())
        .plugin(LivecellPlugin::new().object_store_uploads())
        .boot()
        .await
        .err()
        .expect("an invalid prefix fails closed");
    assert!(error.to_string().contains("prefix"), "{error}");
}

fn settings(
    defaults: &[(&str, serde_json::Value)],
    overrides: &[(&str, serde_json::Value)],
) -> Result<Arc<ObjectStoreUploadSettings>, ConfigError> {
    let mut loader = ConfigLoader::testing();
    for (path, value) in defaults {
        loader = loader.with_default(path, value.clone()).unwrap();
    }
    for (path, value) in overrides {
        loader = loader.with_override(path, value.clone()).unwrap();
    }
    loader
        .load()
        .unwrap()
        .section::<ObjectStoreUploadSettings>()
}

#[test]
fn upload_settings_follow_source_precedence_and_fail_closed() {
    let defaults = settings(&[], &[]).unwrap();
    assert_eq!(defaults.prefix, "uploads");
    assert_eq!(defaults.timeout, Duration::from_secs(10));
    let resolved = settings(
        &[
            ("livecell.uploads.prefix", json!("from-default")),
            ("livecell.uploads.timeout", json!("3s")),
        ],
        &[("livecell.uploads.prefix", json!("from-override"))],
    )
    .unwrap();
    assert_eq!(resolved.prefix, "from-override");
    assert_eq!(resolved.timeout, Duration::from_secs(3));
    for prefix in ["", "../escape", "a/./b"] {
        assert!(
            settings(&[], &[("livecell.uploads.prefix", json!(prefix))]).is_err(),
            "{prefix:?}"
        );
    }
    assert!(
        settings(&[], &[("livecell.uploads.s3", json!({"bucket": "media"}))]).is_err(),
        "the connection keys moved to object_store.s3"
    );
}
