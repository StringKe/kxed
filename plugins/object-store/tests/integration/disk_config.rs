use kxed_core::plugin::{LifecyclePhase, Plugin, PluginManager, ProcessLocalProbe};
use kxed_core::testing::PluginHarness;
use kxed_core::{AppCtx, ConfigLoader, ConfigRepository, ProcessTopology};
use kxed_plugin_object_store::object_store::path::Path;
use kxed_plugin_object_store::{
    AppCtxObjectStore, ObjectStoreClient, ObjectStoreConfig, ObjectStoreError, ObjectStorePlugin,
};
use serde_json::{json, Value};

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
    let cases: Vec<(fn() -> ObjectStorePlugin, Vec<(&str, Value)>, &str)> = vec![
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

/// 各 disk 按名字顺序打开，`beta` 打不开时 `alpha` 已打开：start 失败后缺省存储与具名存储都没有发布。
#[tokio::test]
async fn a_disk_that_cannot_open_rolls_back_the_disks_already_opened() {
    let directory = tempfile::tempdir().unwrap();
    let occupied = directory.path().join("occupied");
    std::fs::write(&occupied, "not a directory").unwrap();
    let alpha = directory.path().join("alpha").display().to_string();
    let config = repository(&[
        ("object_store.default", json!("alpha")),
        ("object_store.disks.alpha.local.root", json!(alpha)),
        (
            "object_store.disks.beta.local.root",
            json!(occupied.display().to_string()),
        ),
    ]);
    let mut manager = PluginManager::new();
    manager.provide_framework_state(config).unwrap();
    manager
        .provide_framework_state(ProcessTopology::default())
        .unwrap();
    manager.register(ObjectStorePlugin::new()).unwrap();
    let error = manager.boot().await.expect_err("beta cannot open");
    assert!(
        error.to_string().contains("disks.beta.local: root"),
        "{error}"
    );
    let ctx = AppCtx::new(manager.app_state());
    assert!(ctx.object_store().is_err());
    assert!(ctx.object_store_of("alpha").is_err());
    assert_eq!(manager.lifecycle().phase(), LifecyclePhase::Failed);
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
    assert!(
        from_env.join("public").is_dir(),
        "the prefix from the file joins the root from .env"
    );
    assert!(!from_file.exists());
    let refused = media.put(&Path::from("a.txt"), "x").await.unwrap_err();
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
fn the_disk_tree_is_secret_and_the_default_disk_is_cluster_consistent() {
    let check = kxed_core::section_checks()
        .into_iter()
        .find(|check| check.namespace == "object_store")
        .expect("object_store is registered");
    assert_eq!(check.secret_keys, ["disks"]);
    assert_eq!(check.cluster_consistent, ["default"]);
}
