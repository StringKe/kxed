//! 上传 token 的签名密钥：缺省从 `app.key` 派生并随 `app.previous_keys` 轮换，显式 `token_key` 使用 `previous_token_keys` 校验轮换前签发的 token；缺密钥时预检与 build 给出同一结论。

use super::{anonymous, request, request_by, token_key};
use crate::livecell::object_upload::{ObjectStoreUploadConfig, ObjectStoreUploads};
use crate::livecell::LivecellPlugin;
use base64::engine::general_purpose::STANDARD;
use base64::Engine;
use bytes::Bytes;
use kxed_core::crypto::AppConfig;
use kxed_core::plugin::{Plugin, ProcessLocalProbe};
use kxed_core::testing::{PluginHarness, RunningPluginHarness};
use kxed_core::{ConfigError, ConfigLoader};
use kxed_livecell::{LiveErrorKind, UploadLocality, Viewer};
use object_store::memory::InMemory;
use object_store::ObjectStore;
use serde_json::{json, Value};
use std::sync::Arc;
use std::time::Duration;

/// 32 字节 `k` 的 base64。
const TOKEN_KEY: &str = "a2tra2tra2tra2tra2tra2tra2tra2tra2tra2tra2s=";

fn secret(byte: u8, len: usize) -> String {
    STANDARD.encode(vec![byte; len])
}

fn app_key_b64(seed: u8) -> String {
    let bytes: [u8; 64] =
        std::array::from_fn(|i| seed.wrapping_add((i as u8).wrapping_mul(37)) ^ (i as u8));
    STANDARD.encode(bytes)
}

fn stores(store: Arc<dyn ObjectStore>) -> crate::object_store::ObjectStorePlugin {
    let stores = crate::object_store::ObjectStoreClient::new(store);
    crate::object_store::ObjectStorePlugin::with_stores(stores)
}

fn in_memory_stores() -> crate::object_store::ObjectStorePlugin {
    stores(Arc::new(InMemory::new()))
}

/// 前后几次启动共用一个存储，模拟滚动重启后同一批对象仍在。
async fn boot(store: &Arc<dyn ObjectStore>, keys: &[(&str, Value)]) -> RunningPluginHarness {
    let mut harness = PluginHarness::new();
    for (path, value) in keys {
        harness = harness.config_override(path, value.clone());
    }
    harness
        .plugin(stores(store.clone()))
        .plugin(LivecellPlugin::new().with_object_store_uploads())
        .boot()
        .await
        .unwrap()
}

#[tokio::test]
async fn the_plugin_switch_installs_a_shared_handler_over_the_object_store_plugin() {
    let livecell = LivecellPlugin::new().with_object_store_uploads();
    let runtime = livecell.runtime();
    let mut running = PluginHarness::new()
        .config_override("livecell.uploads.prefix", "media")
        .config_override("livecell.uploads.timeout", "2s")
        .config_override("livecell.uploads.token_key", TOKEN_KEY)
        .config_override("app.key", app_key_b64(1))
        .plugin(in_memory_stores())
        .plugin(livecell)
        .boot()
        .await
        .unwrap();
    assert_eq!(runtime.upload_locality(), Some(UploadLocality::Shared));
    let uploads = running.state::<ObjectStoreUploads>().unwrap();
    let file = uploads.put(request("a.txt", b"a")).await.unwrap();
    assert!(file.token.starts_with("media/"), "{}", file.token);
    assert!(
        token_key(b'k').open(&file.token, &anonymous()).is_some(),
        "an explicit token_key wins over app.key"
    );
    assert_eq!(uploads.client.timeout(), Duration::from_secs(2));
    running.shutdown().await.unwrap();
}

#[tokio::test]
async fn tokens_derived_from_app_key_survive_a_rotation_until_the_old_key_is_removed() {
    let store: Arc<dyn ObjectStore> = Arc::new(InMemory::new());
    let viewer = Viewer::authenticated("alice").with_tenant("a");
    let mut before = boot(&store, &[("app.key", json!(app_key_b64(1)))]).await;
    let old = before.state::<ObjectStoreUploads>().unwrap();
    let old = old
        .put(request_by("a.txt", b"a", viewer.clone()))
        .await
        .unwrap();
    before.shutdown().await.unwrap();

    let rotation = [
        ("app.key", json!(app_key_b64(2))),
        ("app.previous_keys", json!([app_key_b64(1)])),
    ];
    let mut rotated = boot(&store, &rotation).await;
    let uploads = rotated.state::<ObjectStoreUploads>().unwrap();
    assert_eq!(
        uploads.get(&old.token, &viewer).await.unwrap(),
        Bytes::from_static(b"a")
    );
    let fresh = uploads
        .put(request_by("b.txt", b"b", viewer.clone()))
        .await
        .unwrap();
    rotated.shutdown().await.unwrap();

    let mut dropped = boot(&store, &[("app.key", json!(app_key_b64(2)))]).await;
    let uploads = dropped.state::<ObjectStoreUploads>().unwrap();
    assert!(uploads.accepts(&fresh.token, &viewer));
    assert!(!uploads.accepts(&old.token, &viewer));
    let gone = uploads.get(&old.token, &viewer).await.unwrap_err();
    assert_eq!(gone.kind(), LiveErrorKind::NotFound);
    dropped.shutdown().await.unwrap();
}

#[tokio::test]
async fn object_store_uploads_fail_startup_without_the_object_store_plugin() {
    let error = PluginHarness::new()
        .config_override("livecell.uploads.token_key", TOKEN_KEY)
        .plugin(LivecellPlugin::new().with_object_store_uploads())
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
    let error = PluginHarness::new()
        .config_override("livecell.uploads.prefix", "../escape")
        .config_override("livecell.uploads.token_key", TOKEN_KEY)
        .plugin(in_memory_stores())
        .plugin(LivecellPlugin::new().with_object_store_uploads())
        .boot()
        .await
        .err()
        .expect("an invalid prefix fails closed");
    assert!(error.to_string().contains("prefix"), "{error}");
}

/// 既没有 `app.key` 也没有 `token_key` 时，`config check` 预检与 build 要给出同一个结论。
#[tokio::test]
async fn a_missing_signing_key_fails_the_config_check_and_the_build_alike() {
    let probe = ProcessLocalProbe::new(ConfigLoader::testing().load().unwrap(), Vec::new());
    let checked = LivecellPlugin::new()
        .with_object_store_uploads()
        .check_config(&probe)
        .expect_err("the config check rejects uploads without a signing key")
        .to_string();
    assert!(checked.contains("app.key"), "{checked}");
    assert!(checked.contains("token_key"), "{checked}");
    let error = PluginHarness::new()
        .plugin(in_memory_stores())
        .plugin(LivecellPlugin::new().with_object_store_uploads())
        .boot()
        .await
        .err()
        .expect("uploads without a signing key fail closed");
    assert!(error.is_configuration(), "{error}");
    assert!(error.to_string().contains(&checked), "{error}\n{checked}");
}

fn settings(
    defaults: &[(&str, Value)],
    overrides: &[(&str, Value)],
) -> Result<Arc<ObjectStoreUploadConfig>, ConfigError> {
    let mut loader = ConfigLoader::testing()
        .with_default("livecell.uploads.token_key", json!(TOKEN_KEY))
        .unwrap();
    for (path, value) in defaults {
        loader = loader.with_default(path, value.clone()).unwrap();
    }
    for (path, value) in overrides {
        loader = loader.with_override(path, value.clone()).unwrap();
    }
    loader.load().unwrap().config::<ObjectStoreUploadConfig>()
}

fn no_app_key() -> Arc<AppConfig> {
    ConfigLoader::testing()
        .load()
        .unwrap()
        .config::<AppConfig>()
        .unwrap()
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
        .signing_key(&no_app_key())
        .unwrap()
        .sign("uploads/p/x", &anonymous());
    assert!(token_key(b'k').open(&issued, &anonymous()).is_some());
    assert!(!format!("{configured:?}").contains(TOKEN_KEY));
    let short = "c2hvcnQtYnV0LXNlY3JldA==";
    for key in [short, "not base64!", ""] {
        for (path, value) in [
            ("livecell.uploads.token_key", json!(key)),
            ("livecell.uploads.previous_token_keys", json!([key])),
        ] {
            let error = settings(&[], &[(path, value)]).unwrap_err().to_string();
            assert!(error.contains("token_key"), "{error}");
            assert!(key.is_empty() || !error.contains(key), "{error}");
        }
    }
}

#[test]
fn the_token_key_accepts_the_app_key_spelling() {
    let prefixed = format!(" base64:{}\n{} ", &TOKEN_KEY[..20], &TOKEN_KEY[20..]);
    let key = settings(&[], &[("livecell.uploads.token_key", json!(prefixed))])
        .unwrap()
        .signing_key(&no_app_key())
        .unwrap();
    let issued = key.sign("uploads/p/x", &anonymous());
    assert!(token_key(b'k').open(&issued, &anonymous()).is_some());
}

#[test]
fn explicit_keys_keep_their_own_previous_keys() {
    let rotated = settings(
        &[],
        &[
            ("livecell.uploads.token_key", json!(secret(b'n', 32))),
            ("livecell.uploads.previous_token_keys", json!([TOKEN_KEY])),
        ],
    )
    .unwrap()
    .signing_key(&no_app_key())
    .unwrap();
    let old = token_key(b'k').sign("uploads/p/x", &anonymous());
    assert_eq!(rotated.open(&old, &anonymous()), Some("uploads/p/x"));
    let fresh = rotated.sign("uploads/p/y", &anonymous());
    assert!(token_key(b'n').open(&fresh, &anonymous()).is_some());
    assert!(token_key(b'k').open(&fresh, &anonymous()).is_none());
    let orphan = ConfigLoader::testing()
        .with_override("livecell.uploads.previous_token_keys", vec![TOKEN_KEY])
        .unwrap()
        .load()
        .unwrap()
        .config::<ObjectStoreUploadConfig>()
        .expect_err("previous keys without an explicit key are rejected")
        .to_string();
    assert!(orphan.contains("previous_token_keys"), "{orphan}");
    assert!(!orphan.contains(TOKEN_KEY), "{orphan}");
}

/// `object_store.default` 指向带 `mirror_to` 的 disk 时，上传与删除都落到镜像 disk。
#[tokio::test]
async fn uploads_over_a_mirrored_default_disk_reach_the_mirror() {
    let mut running = PluginHarness::new()
        .config_override("app.key", app_key_b64(1))
        .config_override("object_store.default", "primary")
        .config_override("object_store.disks.primary.mirror_to", "backup")
        .config_override("object_store.disks.backup.prefix", "b")
        .plugin(crate::object_store::ObjectStorePlugin::memory())
        .plugin(LivecellPlugin::new().with_object_store_uploads())
        .boot()
        .await
        .unwrap();
    let ctx = kxed_core::AppCtx::new(running.app_state());
    let backup = crate::object_store::AppCtxObjectStore::object_store_of(&ctx, "backup").unwrap();
    let uploads = running.state::<ObjectStoreUploads>().unwrap();
    let file = uploads.put(request("a.txt", b"a")).await.unwrap();
    let key = file.token.rsplit_once('/').unwrap().0;
    let key = object_store::path::Path::from(key);
    assert_eq!(backup.get(&key).await.unwrap().as_ref(), b"a");
    uploads.discard(file, anonymous()).await.unwrap();
    assert!(!backup.exists(&key).await.unwrap());
    running.shutdown().await.unwrap();
}
