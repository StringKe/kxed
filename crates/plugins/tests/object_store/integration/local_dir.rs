use kxed_core::plugin::{Plugin, ProcessLocalProbe};
use kxed_core::testing::PluginHarness;
use kxed_core::{ConfigLoader, ProcessLocalSurface, ProcessTopology};
use kxed_plugins::object_store::object_store::path::Path;
use kxed_plugins::object_store::object_store::signer::Method;
use kxed_plugins::object_store::{ObjectStoreClient, ObjectStoreError, ObjectStorePlugin};
use std::time::Duration;

fn local_root(directory: &tempfile::TempDir) -> String {
    directory.path().join("storage/app").display().to_string()
}

/// 只写 `object_store.local.root`：`ObjectStorePlugin::new()` 不读 `object_store.s3`，目录不存在时由 start 创建。
#[tokio::test]
async fn the_local_root_alone_selects_a_directory_store_and_creates_it() {
    let directory = tempfile::tempdir().unwrap();
    let root = local_root(&directory);
    let mut running = PluginHarness::new()
        .config_override("object_store.local.root", root.clone())
        .plugin(ObjectStorePlugin::new())
        .boot()
        .await
        .unwrap();
    assert!(running.status::<ObjectStorePlugin>().unwrap().ready);
    let stores = running.state::<ObjectStoreClient>().unwrap();
    assert!(stores.is_process_local());

    let small = Path::from("exports/report.csv");
    stores.put(&small, "0123456789").await.unwrap();
    assert!(
        std::path::Path::new(&root)
            .join("exports/report.csv")
            .is_file()
    );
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

    let escaped = Path::from("../outside.txt");
    stores.put(&escaped, "kept inside").await.unwrap();
    assert!(!directory.path().join("storage/outside.txt").exists());
    assert!(stores.exists(&escaped).await.unwrap());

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

fn probe(overrides: &[(&str, &str)]) -> ProcessLocalProbe {
    let mut loader = ConfigLoader::testing();
    for (path, value) in overrides {
        loader = loader.with_override(path, *value).unwrap();
    }
    ProcessLocalProbe::new(loader.load().unwrap(), Vec::new())
}

async fn boot_error(overrides: &[(&str, &str)]) -> kxed_core::testing::PluginHarnessError {
    let mut harness = PluginHarness::new();
    for (path, value) in overrides {
        harness = harness.config_override(path, *value);
    }
    harness
        .plugin(ObjectStorePlugin::new())
        .boot()
        .await
        .err()
        .expect("the plugin must refuse this configuration")
}

/// 预检与 start 同一判据：两段同时配置、`root` 为空，都在两边以配置错误失败。
#[tokio::test]
async fn conflicting_or_empty_local_settings_fail_the_config_check_and_the_build_alike() {
    let both = [
        ("object_store.local.root", "storage"),
        ("object_store.s3.bucket", "media"),
    ];
    let empty = [("object_store.local.root", " ")];
    for (overrides, expected) in [
        (&both[..], "both configured"),
        (&empty[..], "root is required"),
    ] {
        let checked = ObjectStorePlugin::new()
            .check_config(&probe(overrides))
            .expect_err("the config check rejects it")
            .to_string();
        assert!(checked.contains(expected), "{checked}");
        let error = boot_error(overrides).await;
        assert!(error.to_string().contains(expected), "{error}");
        assert!(error.is_configuration(), "{error}");
    }
}

/// `root` 是已有的普通文件时预检看不出来（预检不碰文件系统），start 以配置错误失败并回滚，不留下 `ObjectStoreClient`。
#[tokio::test]
async fn a_root_that_is_a_file_fails_the_start_and_rolls_back() {
    let directory = tempfile::tempdir().unwrap();
    let file = directory.path().join("occupied");
    std::fs::write(&file, "not a directory").unwrap();
    let root = file.display().to_string();
    let error = boot_error(&[("object_store.local.root", &root)]).await;
    assert!(
        error
            .to_string()
            .contains("cannot be used as the object directory"),
        "{error}"
    );
    assert!(error.is_configuration(), "{error}");
    let direct = ObjectStoreClient::local(&file).unwrap_err();
    assert!(
        direct
            .to_string()
            .starts_with("config section object_store.local: root "),
        "{direct}"
    );
}

#[tokio::test]
async fn a_local_directory_refuses_a_cluster_unless_acknowledged() {
    let directory = tempfile::tempdir().unwrap();
    let root = local_root(&directory);
    let surfaces = ObjectStorePlugin::new()
        .process_local_surfaces(&probe(&[("object_store.local.root", &root)]))
        .unwrap();
    assert_eq!(surfaces.len(), 1);
    assert_eq!(surfaces[0].surface, ProcessLocalSurface::ObjectStore);

    let error = PluginHarness::new()
        .config_override("object_store.local.root", root.clone())
        .plugin(ObjectStorePlugin::new())
        .topology(ProcessTopology::cluster())
        .boot()
        .await
        .err()
        .expect("a local directory must not start in a cluster unacknowledged");
    assert!(
        error
            .to_string()
            .contains("fabric.allow_process_local = [\"object_store\"]"),
        "{error}"
    );

    let topology = ProcessTopology::cluster();
    topology.allow_process_local(ProcessLocalSurface::ObjectStore);
    let mut acknowledged = PluginHarness::new()
        .config_override("object_store.local.root", root)
        .plugin(ObjectStorePlugin::new())
        .topology(topology)
        .boot()
        .await
        .unwrap();
    assert!(acknowledged.readiness().is_ready());
    acknowledged.shutdown().await.unwrap();
}
