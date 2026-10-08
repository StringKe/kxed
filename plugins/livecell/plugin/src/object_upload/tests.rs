use super::*;
use kxed_core::{ConfigError, ConfigLoader};
use kxed_livecell::LiveErrorKind;
use object_store::memory::InMemory;
use serde_json::json;

/// 32 字节 `k` 的 base64。
const TOKEN_KEY: &str = "a2tra2tra2tra2tra2tra2tra2tra2tra2tra2tra2s=";

fn token_key(byte: u8) -> UploadTokenKey {
    UploadTokenKey::from_secret(&[byte; 32]).unwrap()
}

fn uploads_over(store: Arc<dyn ObjectStore>, byte: u8) -> ObjectStoreUploads {
    ObjectStoreUploads::new(store, "uploads", token_key(byte)).unwrap()
}

fn uploads() -> ObjectStoreUploads {
    uploads_over(Arc::new(InMemory::new()), 1)
}

fn request(name: &str, bytes: &[u8]) -> UploadRequest {
    request_by(name, bytes, Viewer::anonymous())
}

fn request_by(name: &str, bytes: &[u8], viewer: Viewer) -> UploadRequest {
    UploadRequest {
        page: "0123456789abcdef0123456789abcdef".to_string(),
        field: "attachment".to_string(),
        name: name.to_string(),
        content_type: "application/pdf".to_string(),
        bytes: bytes.to_vec(),
        viewer,
    }
}

fn anonymous() -> Viewer {
    Viewer::anonymous()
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
    let (object, mac) = token.rsplit_once('/').unwrap();
    assert!(object.ends_with("-Q3_report.pdf"), "{token}");
    assert_eq!(mac.len(), 64, "{token}");
    assert_eq!(
        uploads.get(token, &anonymous()).await.unwrap(),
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
    assert_eq!(segments.len(), 4, "{}", file.token);
    assert!(!segments.contains(&".."), "{}", file.token);
    for reference in [
        "uploads/../secrets/key",
        "uploads/./x",
        "other/file",
        "uploads",
        "/etc/passwd",
        "uploads//x",
    ] {
        let signed = uploads.token_key.sign(reference, &anonymous());
        let error = uploads.get(&signed, &anonymous()).await.unwrap_err();
        assert_eq!(error.kind(), LiveErrorKind::NotFound, "{reference}");
    }
    let empty = uploads.get("", &anonymous()).await.unwrap_err();
    assert_eq!(empty.kind(), LiveErrorKind::NotFound);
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
    let gone = uploads.get(&token, &anonymous()).await.unwrap_err();
    assert_eq!(gone.kind(), LiveErrorKind::NotFound);
    uploads.discard(file, Viewer::anonymous()).await.unwrap();
}

/// 拿到对象 key（例如来自预签名 URL 的路径）不等于拿到 token：未签名、改过或别的租户的 token
/// 读不出对象，也删不掉它。
#[tokio::test]
async fn tokens_bind_to_the_issuing_key_and_tenant() {
    let store: Arc<dyn ObjectStore> = Arc::new(InMemory::new());
    let uploads = uploads_over(store.clone(), 1);
    let tenant_b = Viewer::authenticated("bob").with_tenant("b");
    let colleague = Viewer::authenticated("carol").with_tenant("b");
    let tenant_a = Viewer::authenticated("alice").with_tenant("a");
    let file = uploads
        .put(request_by("plan.pdf", b"%PDF", tenant_b.clone()))
        .await
        .unwrap();
    let (object, _) = file.token.rsplit_once('/').unwrap();
    assert!(uploads.verify(&file.token, &colleague));
    assert!(uploads.verifier()(&file.token, &tenant_b));
    assert!(!uploads.verify(&file.token, &tenant_a));
    assert!(!uploads.verifier()(&file.token, &tenant_a));
    assert!(!uploads.verify(object, &tenant_b));
    for (token, viewer) in [(object, &tenant_b), (file.token.as_str(), &tenant_a)] {
        let error = uploads.get(token, viewer).await.unwrap_err();
        assert_eq!(error.kind(), LiveErrorKind::NotFound, "{token}");
        let error = uploads
            .signed_url(token, viewer, Duration::from_secs(60))
            .await
            .unwrap_err();
        assert_eq!(error.kind(), LiveErrorKind::NotFound, "{token}");
    }
    let error = uploads.discard(file.clone(), tenant_a).await.unwrap_err();
    assert_eq!(error.kind(), LiveErrorKind::NotFound);
    let restarted = uploads_over(store.clone(), 1);
    assert_eq!(
        restarted.get(&file.token, &colleague).await.unwrap(),
        Bytes::from_static(b"%PDF"),
        "another process with the same secret reads the token"
    );
    let rotated = uploads_over(store, 2);
    assert!(!rotated.verify(&file.token, &tenant_b));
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
    let plain = uploads();
    let token = plain.token_key.sign("uploads/p/x", &anonymous());
    let unsigned = plain
        .signed_url(&token, &anonymous(), Duration::from_secs(60))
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
        .config_override("livecell.uploads.token_key_base64", TOKEN_KEY)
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
        .config_override("livecell.uploads.token_key_base64", TOKEN_KEY)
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
        .config_override("livecell.uploads.token_key_base64", TOKEN_KEY)
        .plugin(in_memory_stores())
        .plugin(LivecellPlugin::new().object_store_uploads())
        .boot()
        .await
        .err()
        .expect("an invalid prefix fails closed");
    assert!(error.to_string().contains("prefix"), "{error}");
}

/// 部署漏配整段 `livecell.uploads` 时 section 没有任何取值，`KXED_CONFIG_CHECK` 预检与 build 要给出同一个结论。
#[tokio::test]
async fn a_missing_token_key_fails_the_config_check_and_the_build_alike() {
    use crate::LivecellPlugin;
    use kxed_core::plugin::{Plugin, ProcessLocalProbe};
    use kxed_core::testing::PluginHarness;
    let probe = ProcessLocalProbe::new(ConfigLoader::testing().load().unwrap(), Vec::new());
    let checked = LivecellPlugin::new()
        .object_store_uploads()
        .check_config(&probe)
        .expect_err("the config check rejects uploads without a signing key")
        .to_string();
    assert!(checked.contains("token_key_base64"), "{checked}");
    let error = PluginHarness::new()
        .plugin(in_memory_stores())
        .plugin(LivecellPlugin::new().object_store_uploads())
        .boot()
        .await
        .err()
        .expect("uploads without a signing key fail closed");
    assert!(error.to_string().contains("token_key_base64"), "{error}");
}

fn settings(
    defaults: &[(&str, serde_json::Value)],
    overrides: &[(&str, serde_json::Value)],
) -> Result<Arc<ObjectStoreUploadSettings>, ConfigError> {
    let mut loader = ConfigLoader::testing()
        .with_default("livecell.uploads.token_key_base64", json!(TOKEN_KEY))
        .unwrap();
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

#[test]
fn the_token_key_is_validated_without_echoing_it() {
    let configured = settings(&[], &[]).unwrap();
    let issued = configured
        .token_key()
        .unwrap()
        .sign("uploads/p/x", &anonymous());
    assert!(token_key(b'k').open(&issued, &anonymous()).is_some());
    assert!(!format!("{configured:?}").contains(TOKEN_KEY));
    let short = "c2hvcnQtYnV0LXNlY3JldA==";
    for key in [short, "not base64!", ""] {
        let error = settings(&[], &[("livecell.uploads.token_key_base64", json!(key))])
            .unwrap_err()
            .to_string();
        assert!(error.contains("token_key_base64"), "{error}");
        assert!(key.is_empty() || !error.contains(key), "{error}");
    }
}
