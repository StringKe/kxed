use axum::http::StatusCode;
use kxed_core::testing::PluginHarness;
use kxed_core::{AppCtx, AppErr};
use kxed_plugin_object_store::object_store::path::Path;
use kxed_plugin_object_store::object_store::signer::Method;
use kxed_plugin_object_store::object_store::ObjectStoreExt;
use kxed_plugin_object_store::{AppCtxObjectStore, ObjectStoreError, ObjectStorePlugin};
use std::time::Duration;

/// `memory()` 下每个具名 disk 各一份进程内存储：同一个 key 在缺省存储与两个 disk 里互不可见，带前缀的 disk 列举时不带前缀。
#[tokio::test]
async fn memory_disks_never_see_each_other_or_the_default_store() {
    let mut running = PluginHarness::new()
        .config_override("object_store.disks.avatars.read_only", false)
        .config_override("object_store.disks.exports.prefix", "reports/2026")
        .plugin(ObjectStorePlugin::memory())
        .boot()
        .await
        .unwrap();
    let ctx = AppCtx::new(running.app_state());
    let avatars = ctx.object_store_of("avatars").unwrap();
    let exports = ctx.object_store_of("exports").unwrap();
    let default = ctx.object_store().unwrap();
    let key = Path::from("shared/key");
    avatars.put(&key, "avatar").await.unwrap();
    assert!(!exports.exists(&key).await.unwrap());
    assert!(!default.exists(&key).await.unwrap());
    exports.put(&key, "export").await.unwrap();
    assert_eq!(avatars.get(&key).await.unwrap().as_ref(), b"avatar");
    assert_eq!(exports.get(&key).await.unwrap().as_ref(), b"export");
    let page = exports.list(None, None, 10).await.unwrap();
    let keys: Vec<&Path> = page.objects.iter().map(|meta| &meta.location).collect();
    assert_eq!(keys, [&key]);
    running.shutdown().await.unwrap();
}

#[tokio::test]
async fn an_unknown_disk_and_a_missing_plugin_are_wiring_errors() {
    let mut running = PluginHarness::new()
        .config_override("object_store.disks.avatars.read_only", false)
        .plugin(ObjectStorePlugin::memory())
        .boot()
        .await
        .unwrap();
    let unknown = AppCtx::new(running.app_state())
        .object_store_of("archive")
        .unwrap_err();
    assert_eq!(unknown.status(), StatusCode::INTERNAL_SERVER_ERROR);
    assert_eq!(unknown.code(), Some("state_not_registered"));
    running.shutdown().await.unwrap();

    let mut bare = PluginHarness::new().boot().await.unwrap();
    let missing = AppCtx::new(bare.app_state())
        .object_store_of("avatars")
        .unwrap_err();
    assert_eq!(missing.status(), StatusCode::INTERNAL_SERVER_ERROR);
    assert_eq!(missing.code(), Some("state_not_registered"));
    bare.shutdown().await.unwrap();
}

/// 两个 disk 指向同一个目录：`object_store.default` 选中的可写 disk 写入，只读 disk 读得到，任何写法的写入都被拒。
#[tokio::test]
async fn a_read_only_disk_reads_the_default_disk_and_refuses_every_write() {
    let directory = tempfile::tempdir().unwrap();
    let root = directory.path().display().to_string();
    let mut running = PluginHarness::new()
        .config_override("object_store.default", "uploads")
        .config_override("object_store.disks.uploads.local.root", root.as_str())
        .config_override("object_store.disks.archive.local.root", root.as_str())
        .config_override("object_store.disks.archive.read_only", true)
        .plugin(ObjectStorePlugin::new())
        .boot()
        .await
        .unwrap();
    let ctx = AppCtx::new(running.app_state());
    let uploads = ctx.object_store().unwrap();
    let archive = ctx.object_store_of("archive").unwrap();
    let key = Path::from("2026/report.csv");
    uploads.put(&key, "0123").await.unwrap();
    assert_eq!(archive.get(&key).await.unwrap().as_ref(), b"0123");
    let named = ctx.object_store_of("uploads").unwrap();
    assert_eq!(named.get(&key).await.unwrap().as_ref(), b"0123");

    let other = Path::from("2026/copy.csv");
    let ttl = Duration::from_secs(60);
    let refusals = [
        archive.put(&other, "x").await.map(drop),
        archive.delete(&key).await,
        archive.copy(&key, &other).await,
        archive.rename(&key, &other).await,
        archive.writer(&other).await.map(drop),
        archive.writer_bounded(&other, 4).await.map(drop),
        archive.signed_url(Method::PUT, &key, ttl).await.map(drop),
        archive
            .bounded(archive.store().put(&other, "x".into()))
            .await
            .map(drop),
    ];
    for refused in refusals {
        let error = refused.unwrap_err();
        assert!(matches!(error, ObjectStoreError::ReadOnly), "{error:?}");
        let response = AppErr::from(error);
        assert_eq!(response.status(), StatusCode::INTERNAL_SERVER_ERROR);
        assert_eq!(response.code(), Some("object_store_write_forbidden"));
    }
    assert!(uploads.exists(&key).await.unwrap());
    assert!(!uploads.exists(&other).await.unwrap());
    let unsigned = archive
        .signed_url(Method::GET, &key, ttl)
        .await
        .unwrap_err();
    assert!(
        matches!(unsigned, ObjectStoreError::Unsigned),
        "{unsigned:?}"
    );
    running.shutdown().await.unwrap();
}

/// 本机目录 disk 的 `prefix` 并进目录：两个 disk 共用一个目录，同名 key 落到各自前缀下。
#[tokio::test]
async fn local_disk_prefixes_keep_the_same_key_apart_in_one_directory() {
    let directory = tempfile::tempdir().unwrap();
    let root = directory.path().display().to_string();
    let mut running = PluginHarness::new()
        .config_override("object_store.local.root", root.as_str())
        .config_override("object_store.disks.public.local.root", root.as_str())
        .config_override("object_store.disks.public.prefix", "public")
        .config_override("object_store.disks.private.local.root", root.as_str())
        .config_override("object_store.disks.private.prefix", "private/files")
        .plugin(ObjectStorePlugin::new())
        .boot()
        .await
        .unwrap();
    let ctx = AppCtx::new(running.app_state());
    let key = Path::from("a.txt");
    for disk in ["public", "private"] {
        let store = ctx.object_store_of(disk).unwrap();
        store.put(&key, disk.to_owned()).await.unwrap();
    }
    let default = ctx.object_store().unwrap();
    assert_eq!(
        default
            .get(&Path::from("public/a.txt"))
            .await
            .unwrap()
            .as_ref(),
        b"public"
    );
    assert_eq!(
        default
            .get(&Path::from("private/files/a.txt"))
            .await
            .unwrap()
            .as_ref(),
        b"private"
    );
    assert!(!default.exists(&key).await.unwrap());
    let public = ctx.object_store_of("public").unwrap();
    let page = public.list(None, None, 10).await.unwrap();
    let keys: Vec<&Path> = page.objects.iter().map(|meta| &meta.location).collect();
    assert_eq!(keys, [&key]);
    running.shutdown().await.unwrap();
}
