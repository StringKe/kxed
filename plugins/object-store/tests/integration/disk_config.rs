use kxed_core::plugin::{LifecyclePhase, Plugin, PluginManager, ProcessLocalProbe};
use kxed_core::testing::PluginHarness;
use kxed_core::{AppCtx, ConfigLoader, ConfigRepository, ProcessTopology};
use kxed_plugin_object_store::object_store::memory::InMemory;
use kxed_plugin_object_store::object_store::path::Path;
use kxed_plugin_object_store::{
    AppCtxObjectStore, ObjectStoreClient, ObjectStoreConfig, ObjectStoreError, ObjectStorePlugin,
};
use serde_json::{json, Value};
use std::sync::Arc;

const SECRET: &str = "wJalrXUtnFEMI-disk-secret";

fn repository(overrides: &[(&str, Value)]) -> ConfigRepository {
    let mut loader = ConfigLoader::testing();
    for (path, value) in overrides {
        loader = loader.with_override(path, value.clone()).unwrap();
    }
    loader.load().unwrap()
}

/// 预检与 start 对同一份错误配置给出同一结论，且都是配置错误。
async fn same_verdict(
    plugin: fn() -> ObjectStorePlugin,
    overrides: &[(&str, Value)],
    expected: &str,
) {
    let probe = ProcessLocalProbe::new(repository(overrides), Vec::new());
    let checked = plugin()
        .check_config(&probe)
        .expect_err("the config check rejects it")
        .to_string();
    assert!(checked.contains(expected), "{expected}: {checked}");
    let mut harness = PluginHarness::new();
    for (path, value) in overrides {
        harness = harness.config_override(path, value.clone());
    }
    let error = harness
        .plugin(plugin())
        .boot()
        .await
        .err()
        .expect("start rejects it");
    assert!(error.to_string().contains(expected), "{expected}: {error}");
    assert!(error.is_configuration(), "{error}");
}

fn supplied() -> ObjectStorePlugin {
    ObjectStorePlugin::with_stores(ObjectStoreClient::memory())
}

#[tokio::test]
async fn invalid_disk_settings_fail_the_config_check_and_the_start_alike() {
    let local = |name: &str| {
        (
            format!("object_store.disks.{name}.local.root"),
            json!("storage"),
        )
    };
    let (media, media_root) = local("media");
    let media = (media.as_str(), media_root);
    let (bad, bad_root) = local("media-2");
    type Case<'a> = (fn() -> ObjectStorePlugin, Vec<(&'a str, Value)>, &'a str);
    let cases: Vec<Case<'_>> = vec![
        (
            ObjectStorePlugin::new,
            vec![(bad.as_str(), bad_root)],
            "must use only a-z, 0-9 and _",
        ),
        (
            ObjectStorePlugin::new,
            vec![media.clone(), ("object_store.default", json!("archive"))],
            "default names disk \"archive\"",
        ),
        (
            ObjectStorePlugin::new,
            vec![
                media.clone(),
                ("object_store.disks.media.s3.bucket", json!("media")),
            ],
            "disks.media: s3 and local are both configured",
        ),
        (
            ObjectStorePlugin::new,
            vec![("object_store.disks.media.prefix", json!("public"))],
            "set disks.media.s3.* or disks.media.local.root",
        ),
        (
            ObjectStorePlugin::new,
            vec![("object_store.disks.media.s3.region", json!("eu-west-1"))],
            "disks.media.s3: bucket is required",
        ),
        (
            ObjectStorePlugin::new,
            vec![
                media.clone(),
                ("object_store.disks.media.prefix", json!("a//b")),
            ],
            "disks.media.prefix must be",
        ),
        (
            ObjectStorePlugin::new,
            vec![
                media.clone(),
                ("object_store.disks.media.prifix", json!("a")),
            ],
            "prifix",
        ),
        (
            ObjectStorePlugin::new,
            vec![
                media.clone(),
                ("object_store.default", json!("media")),
                ("object_store.s3.bucket", json!("media")),
            ],
            "object_store.s3 and object_store.local are not read",
        ),
        (
            supplied,
            vec![media.clone(), ("object_store.default", json!("media"))],
            "with_stores already supplies the default store",
        ),
    ];
    for (plugin, overrides, expected) in cases {
        same_verdict(plugin, &overrides, expected).await;
    }
}

/// 缺省存储与 `alpha` 先打开，`beta` 打不开：start 为缺省存储做的句柄被丢弃（底层存储只剩测试与 plugin 字段两个持有者），什么都没有发布。
#[tokio::test]
async fn a_disk_that_cannot_open_releases_the_stores_already_opened() {
    let directory = tempfile::tempdir().unwrap();
    let occupied = directory.path().join("occupied");
    std::fs::write(&occupied, "not a directory").unwrap();
    let alpha = directory.path().join("alpha").display().to_string();
    let config = repository(&[
        ("object_store.disks.alpha.local.root", json!(alpha)),
        (
            "object_store.disks.beta.local.root",
            json!(occupied.display().to_string()),
        ),
    ]);
    let inner = Arc::new(InMemory::new());
    let supplied = ObjectStoreClient::new(inner.clone());
    let mut manager = PluginManager::new();
    manager.provide_framework_state(config).unwrap();
    manager
        .provide_framework_state(ProcessTopology::default())
        .unwrap();
    manager
        .register(ObjectStorePlugin::with_stores(supplied))
        .unwrap();
    assert_eq!(Arc::strong_count(&inner), 2);
    let error = manager.boot().await.expect_err("beta cannot open");
    assert!(
        error.to_string().contains("disks.beta.local: root"),
        "{error}"
    );
    assert_eq!(
        Arc::strong_count(&inner),
        2,
        "the started default handle was released"
    );
    let ctx = AppCtx::new(manager.app_state());
    assert!(ctx.object_store().is_err());
    assert!(ctx.object_store_of("alpha").is_err());
    assert_eq!(manager.lifecycle().phase(), LifecyclePhase::Failed);
}

/// 只读的本机 disk 只读已有目录：目录不存在时 start 以配置错误失败，也不替它建出空目录。
#[tokio::test]
async fn a_read_only_local_disk_never_creates_its_directory() {
    let directory = tempfile::tempdir().unwrap();
    let missing = directory.path().join("archive");
    let error = PluginHarness::new()
        .config_override(
            "object_store.local.root",
            directory.path().display().to_string(),
        )
        .config_override(
            "object_store.disks.archive.local.root",
            missing.display().to_string(),
        )
        .config_override("object_store.disks.archive.read_only", true)
        .plugin(ObjectStorePlugin::new())
        .boot()
        .await
        .err()
        .expect("a missing read-only directory fails the start");
    assert!(
        error.to_string().contains("disks.archive.local: root"),
        "{error}"
    );
    assert!(error.is_configuration(), "{error}");
    assert!(!missing.exists());
}

/// `.env` 覆盖 `config/object_store.toml` 里同一个 disk 的键，文件里的其他键保留；环境变量的 `"true"` 按布尔读。
#[tokio::test]
async fn environment_values_override_the_file_for_a_disk() {
    let root = tempfile::tempdir().unwrap();
    let from_file = root.path().join("from-file");
    let from_env = root.path().join("from-env");
    std::fs::create_dir_all(root.path().join("config")).unwrap();
    let file = format!(
        "default = \"media\"\n[disks.media]\nprefix = \"public\"\n[disks.media.local]\nroot = \"{}\"\n",
        from_file.display()
    );
    std::fs::write(root.path().join("config/object_store.toml"), file).unwrap();
    let env = format!(
        "KXED__OBJECT_STORE__DISKS__MEDIA__LOCAL__ROOT={}\nKXED__OBJECT_STORE__DISKS__MEDIA__READ_ONLY=true\n",
        from_env.display()
    );
    std::fs::write(root.path().join(".env"), env).unwrap();
    std::fs::create_dir_all(from_env.join("public")).unwrap();
    std::fs::write(from_env.join("public/a.txt"), "from env").unwrap();
    let config = ConfigLoader::testing()
        .root(root.path())
        .read_files(true)
        .read_dotenv(true)
        .load()
        .unwrap();
    let mut manager = PluginManager::new();
    manager.provide_framework_state(config).unwrap();
    manager
        .provide_framework_state(ProcessTopology::default())
        .unwrap();
    manager.register(ObjectStorePlugin::new()).unwrap();
    manager.boot().await.unwrap();
    let media = AppCtx::new(manager.app_state())
        .object_store_of("media")
        .unwrap();
    let key = Path::from("a.txt");
    let read = media.get(&key).await.unwrap();
    assert_eq!(
        read.as_ref(),
        b"from env",
        "the prefix from the file joins the root from .env"
    );
    assert!(!from_file.exists());
    let refused = media.put(&key, "x").await.unwrap_err();
    assert!(matches!(refused, ObjectStoreError::ReadOnly), "{refused:?}");
    manager.shutdown().await.unwrap();
}

/// disk 的凭据与 `object_store.s3` 一样是 `SecretString`：section 报错与 Debug 都不带出原值，写进非字符串键时也不回显。
#[test]
fn disk_credentials_never_reach_errors_or_debug_output() {
    let secret = (
        "object_store.disks.media.s3.secret_access_key",
        json!(SECRET),
    );
    let invalid = repository(&[
        secret.clone(),
        ("object_store.disks.media.s3.bucket", json!("media")),
        ("object_store.disks.media.s3.region", json!(" ")),
    ])
    .config::<ObjectStoreConfig>()
    .unwrap_err()
    .to_string();
    assert!(
        invalid.contains("disks.media.s3: region is required") && !invalid.contains(SECRET),
        "{invalid}"
    );
    let mistyped = repository(&[("object_store.disks.media.read_only", json!(SECRET))])
        .config::<ObjectStoreConfig>()
        .unwrap_err()
        .to_string();
    assert!(
        mistyped.contains("disks.media.read_only") && !mistyped.contains(SECRET),
        "{mistyped}"
    );
    let settings = repository(&[
        secret,
        ("object_store.disks.media.s3.bucket", json!("media")),
    ])
    .config::<ObjectStoreConfig>()
    .unwrap();
    let debug = format!("{settings:?}");
    assert!(
        debug.contains("media") && !debug.contains(SECRET),
        "{debug}"
    );
}

#[test]
fn disk_credentials_are_secret_and_disk_endpoints_are_cluster_consistent() {
    let check = kxed_core::section_checks()
        .into_iter()
        .find(|check| check.namespace == "object_store")
        .expect("object_store is registered");
    let secret = |field: &str| {
        check
            .secret_keys
            .iter()
            .any(|key| kxed_core::SectionCheck::matches_key(key, field))
    };
    assert!(secret("disks.media.s3.access_key_id") && secret("disks.media.s3.secret_access_key"));
    assert!(!secret("disks.media.s3.bucket") && !secret("disks.media.prefix"));

    let configured = repository(&[
        ("object_store.default", json!("media")),
        ("object_store.disks.media.s3.bucket", json!("media")),
        (
            "object_store.disks.media.s3.secret_access_key",
            json!(SECRET),
        ),
        ("object_store.disks.media.prefix", json!("tenant-a")),
        ("object_store.disks.exports.local.root", json!("storage")),
    ]);
    let values = check.cluster_values(&configured);
    let keys: Vec<&str> = values.iter().map(|(key, _)| key.as_str()).collect();
    assert_eq!(
        keys,
        [
            "object_store.default",
            "object_store.disks.exports.mirror_to",
            "object_store.disks.media.mirror_to",
            "object_store.disks.exports.mirror_policy",
            "object_store.disks.media.mirror_policy",
            "object_store.disks.exports.prefix",
            "object_store.disks.media.prefix",
            "object_store.disks.exports.read_only",
            "object_store.disks.media.read_only",
            "object_store.disks.exports.s3.bucket",
            "object_store.disks.media.s3.bucket",
            "object_store.disks.exports.s3.region",
            "object_store.disks.media.s3.region",
            "object_store.disks.exports.s3.endpoint",
            "object_store.disks.media.s3.endpoint",
        ]
    );
    assert!(values.contains(&(
        "object_store.disks.media.s3.bucket".to_owned(),
        json!("media")
    )));
    assert!(values.contains(&(
        "object_store.disks.media.prefix".to_owned(),
        json!("tenant-a")
    )));
    assert!(!values.iter().any(|(_, value)| value == &json!(SECRET)));
}
