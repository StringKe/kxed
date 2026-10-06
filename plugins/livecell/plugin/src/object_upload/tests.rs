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

#[tokio::test]
async fn the_plugin_switch_installs_a_shared_handler_or_fails_without_a_bucket() {
    use crate::LivecellPlugin;
    use kxed_core::testing::PluginHarness;
    let missing = PluginHarness::new()
        .plugin(LivecellPlugin::new().s3_uploads())
        .boot()
        .await;
    assert!(missing.is_err(), "a missing bucket must fail the build");
    let livecell = LivecellPlugin::new().s3_uploads();
    let runtime = livecell.runtime();
    let mut running = PluginHarness::new()
        .config_override("livecell.uploads.s3.bucket", "media")
        .config_override("livecell.uploads.s3.endpoint", "http://127.0.0.1:9")
        .config_override("livecell.uploads.s3.allow_http", true)
        .plugin(livecell)
        .boot()
        .await
        .unwrap();
    assert_eq!(runtime.upload_locality(), Some(UploadLocality::Shared));
    assert!(running.state::<ObjectStoreUploads>().is_some());
    running.shutdown().await.unwrap();
}

fn settings(
    defaults: &[(&str, serde_json::Value)],
    overrides: &[(&str, serde_json::Value)],
) -> Result<Arc<S3UploadSettings>, ConfigError> {
    let mut loader = ConfigLoader::testing();
    for (path, value) in defaults {
        loader = loader.with_default(path, value.clone()).unwrap();
    }
    for (path, value) in overrides {
        loader = loader.with_override(path, value.clone()).unwrap();
    }
    loader.load().unwrap().section::<S3UploadSettings>()
}

#[test]
fn s3_settings_follow_source_precedence() {
    let resolved = settings(
        &[
            ("livecell.uploads.s3.bucket", json!("from-default")),
            ("livecell.uploads.s3.region", json!("eu-west-1")),
        ],
        &[("livecell.uploads.s3.bucket", json!("from-override"))],
    )
    .unwrap();
    assert_eq!(resolved.bucket, "from-override");
    assert_eq!(resolved.region, "eu-west-1");
    assert_eq!(resolved.prefix, "uploads");
    assert_eq!(resolved.timeout, Duration::from_secs(10));
}

#[test]
fn s3_settings_redact_credentials_and_fail_closed_without_a_bucket() {
    let secret = "wJalrXUtnFEMI-super-secret";
    let missing = settings(
        &[],
        &[("livecell.uploads.s3.secret_access_key", json!(secret))],
    )
    .unwrap_err();
    assert!(
        missing.to_string().contains("bucket is required"),
        "{missing}"
    );
    assert!(!missing.to_string().contains(secret));
    let resolved = settings(
        &[],
        &[
            ("livecell.uploads.s3.bucket", json!("media")),
            ("livecell.uploads.s3.access_key_id", json!("AKIAEXAMPLE")),
            ("livecell.uploads.s3.secret_access_key", json!(secret)),
        ],
    )
    .unwrap();
    let debug = format!("{resolved:?}");
    assert!(!debug.contains(secret), "{debug}");
    assert!(!debug.contains("AKIAEXAMPLE"), "{debug}");
    let invalid = settings(
        &[],
        &[
            ("livecell.uploads.s3.bucket", json!("media")),
            ("livecell.uploads.s3.prefix", json!("../escape")),
        ],
    );
    assert!(invalid.is_err());
    let client = ObjectStoreUploads::s3(&resolved).unwrap();
    assert!(!format!("{client:?}").contains(secret));
}
