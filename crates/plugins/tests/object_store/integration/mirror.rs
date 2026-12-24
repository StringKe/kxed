use bytes::Bytes;
use kxed_core::testing::{PluginHarness, RunningPluginHarness};
use kxed_core::AppCtx;
use kxed_plugins::object_store::object_store::path::Path;
use kxed_plugins::object_store::object_store::{Error as StoreError, ObjectStoreExt};
use kxed_plugins::object_store::{
    AppCtxObjectStore, ObjectStoreClient, ObjectStoreError, ObjectStorePlugin, VariantSpec,
};
use metrics::{Counter, Gauge, Histogram, Key, KeyName, Metadata, Recorder, SharedString, Unit};
use std::collections::BTreeMap;
use std::sync::atomic::{AtomicU64, Ordering};
use std::sync::{Arc, Mutex};

pub const FAILURES: &str = "kxed_object_store_mirror_failure_total{disk=primary}";

/// 按 `name{label=value}` 记下计数器的本地 recorder，只对安装它的线程生效。
#[derive(Default)]
pub struct Counters(Mutex<BTreeMap<String, Arc<AtomicU64>>>);

impl Counters {
    pub fn value(&self, name: &str) -> u64 {
        let counters = self.0.lock().unwrap();
        counters
            .get(name)
            .map_or(0, |value| value.load(Ordering::Relaxed))
    }
}

impl Recorder for Counters {
    fn describe_counter(&self, _: KeyName, _: Option<Unit>, _: SharedString) {}
    fn describe_gauge(&self, _: KeyName, _: Option<Unit>, _: SharedString) {}
    fn describe_histogram(&self, _: KeyName, _: Option<Unit>, _: SharedString) {}

    fn register_counter(&self, key: &Key, _: &Metadata<'_>) -> Counter {
        let labels: Vec<String> = key
            .labels()
            .map(|label| format!("{}={}", label.key(), label.value()))
            .collect();
        let name = format!("{}{{{}}}", key.name(), labels.join(","));
        Counter::from_arc(self.0.lock().unwrap().entry(name).or_default().clone())
    }

    fn register_gauge(&self, _: &Key, _: &Metadata<'_>) -> Gauge {
        Gauge::noop()
    }

    fn register_histogram(&self, _: &Key, _: &Metadata<'_>) -> Histogram {
        Histogram::noop()
    }
}

pub struct Pair {
    pub primary: Arc<ObjectStoreClient>,
    pub backup: Arc<ObjectStoreClient>,
    primary_root: tempfile::TempDir,
    pub backup_root: tempfile::TempDir,
    running: RunningPluginHarness,
}

/// `primary` 镜像到 `backup`，两个 disk 各用一个本机目录；`policy` 为 `None` 时不写 `mirror_policy`。
pub async fn pair(policy: Option<&str>) -> Pair {
    let primary_root = tempfile::tempdir().unwrap();
    let backup_root = tempfile::tempdir().unwrap();
    let mut harness = PluginHarness::new()
        .config_override("object_store.default", "primary")
        .config_override(
            "object_store.disks.primary.local.root",
            primary_root.path().display().to_string(),
        )
        .config_override(
            "object_store.disks.backup.local.root",
            backup_root.path().display().to_string(),
        )
        .config_override("object_store.disks.primary.mirror_to", "backup");
    if let Some(policy) = policy {
        harness = harness.config_override("object_store.disks.primary.mirror_policy", policy);
    }
    let running = harness
        .plugin(ObjectStorePlugin::new())
        .boot()
        .await
        .unwrap();
    let ctx = AppCtx::new(running.app_state());
    Pair {
        primary: ctx.object_store_of("primary").unwrap(),
        backup: ctx.object_store_of("backup").unwrap(),
        primary_root,
        backup_root,
        running,
    }
}

impl Pair {
    /// 让镜像里的 `blocked` 是普通文件，`blocked/..` 下的 key 在镜像里写不进去，主存储不受影响。
    pub fn block_mirror(&self) {
        std::fs::write(self.backup_root.path().join("blocked"), "file").unwrap();
    }

    pub fn unblock_mirror(&self) {
        std::fs::remove_file(self.backup_root.path().join("blocked")).unwrap();
    }

    pub async fn finish(mut self) {
        self.running.shutdown().await.unwrap();
        drop((self.primary_root, self.backup_root));
    }
}

pub async fn read(store: &ObjectStoreClient, key: &Path) -> Option<Bytes> {
    store.get(key).await.ok()
}

/// 写入经主存储再同步到镜像；读只走主存储，镜像里单独写的对象主存储看不到。
#[tokio::test]
async fn writes_reach_the_mirror_and_reads_stay_on_the_primary() {
    let pair = pair(None).await;
    let (primary, backup) = (&pair.primary, &pair.backup);
    let (a, b, c) = (Path::from("a"), Path::from("dir/b"), Path::from("c"));
    primary.put(&a, "alpha").await.unwrap();
    assert_eq!(read(backup, &a).await.unwrap().as_ref(), b"alpha");
    primary.copy(&a, &b).await.unwrap();
    assert_eq!(read(backup, &b).await.unwrap().as_ref(), b"alpha");
    primary.rename(&b, &c).await.unwrap();
    assert_eq!(read(backup, &c).await.unwrap().as_ref(), b"alpha");
    assert!(read(backup, &b).await.is_none());
    primary.delete(&a).await.unwrap();
    assert!(read(backup, &a).await.is_none());
    let mut writer = primary.writer(&Path::from("w")).await.unwrap();
    writer.write(Bytes::from_static(b"streamed")).await.unwrap();
    writer.finish().await.unwrap();
    assert_eq!(
        read(backup, &Path::from("w")).await.unwrap().as_ref(),
        b"streamed"
    );

    backup.put(&Path::from("only-mirror"), "x").await.unwrap();
    assert!(!primary.exists(&Path::from("only-mirror")).await.unwrap());
    pair.finish().await;
}

/// 超过一片的对象经分片上传写入主存储后，按段流式复制到镜像，内容与长度一致。
#[tokio::test]
async fn a_multipart_upload_is_copied_to_the_mirror_in_full() {
    let pair = pair(None).await;
    let key = Path::from("big");
    let body: Vec<u8> = (0..9 * 1024 * 1024 + 17).map(|n| (n % 251) as u8).collect();
    let mut writer = pair.primary.writer(&key).await.unwrap();
    writer.write(Bytes::from(body.clone())).await.unwrap();
    writer.finish().await.unwrap();
    assert_eq!(read(&pair.backup, &key).await.unwrap().as_ref(), &body[..]);
    pair.finish().await;
}

/// 上一次删除停在主存储已删、镜像失败之后：重试时主存储返回 NotFound，镜像里残留的副本照样删掉；镜像仍失败时返回 `Mirror`，不当作已删除。
#[tokio::test]
async fn deleting_an_object_gone_from_the_primary_still_deletes_the_mirror_copy() {
    let pair = pair(None).await;
    let key = Path::from("left");
    pair.backup.put(&key, "mirror-only").await.unwrap();
    let error = pair.primary.delete(&key).await.unwrap_err();
    assert!(error.is_not_found(), "{error:?}");
    assert!(read(&pair.backup, &key).await.is_none());
    pair.backup.put(&key, "mirror-only").await.unwrap();
    let raw = pair
        .primary
        .mirrored_store()
        .delete(&key)
        .await
        .unwrap_err();
    assert!(matches!(raw, StoreError::NotFound { .. }), "{raw:?}");
    assert!(read(&pair.backup, &key).await.is_none());

    pair.block_mirror();
    let blocked = pair
        .primary
        .delete(&Path::from("blocked/a"))
        .await
        .unwrap_err();
    assert!(
        matches!(blocked, ObjectStoreError::Mirror { .. }),
        "{blocked:?}"
    );
    pair.finish().await;
}

/// 变体写镜像失败时主存储上不留变体：镜像恢复后再要同一个变体会重新生成并写到镜像，不被已存在的主存储副本短路。
#[tokio::test]
async fn a_variant_whose_mirror_write_failed_is_regenerated_into_the_mirror() {
    let pair = pair(None).await;
    let source = Path::from("photo");
    let mut png = std::io::Cursor::new(Vec::new());
    image::DynamicImage::ImageRgba8(image::RgbaImage::new(16, 16))
        .write_to(&mut png, image::ImageFormat::Png)
        .unwrap();
    pair.primary.put(&source, png.into_inner()).await.unwrap();
    std::fs::write(pair.backup_root.path().join("photo.variants"), "file").unwrap();
    let spec = VariantSpec::png(8, 8);
    let key = Path::from("photo.variants/8x8.png");
    let error = pair.primary.variant(&source, &spec).await.unwrap_err();
    assert!(
        matches!(error, ObjectStoreError::Mirror { .. }),
        "{error:?}"
    );
    assert!(!pair.primary.exists(&key).await.unwrap());

    std::fs::remove_file(pair.backup_root.path().join("photo.variants")).unwrap();
    assert_eq!(pair.primary.variant(&source, &spec).await.unwrap(), key);
    assert!(pair.backup.exists(&key).await.unwrap());
    pair.finish().await;
}

/// 缺省 `fail`：主存储写入成功并保留，调用方得到 500 `object_store_mirror_failed`，失败计一次；同一个 key 重试 `put` 在镜像恢复后收敛。
#[tokio::test]
async fn the_fail_policy_returns_an_error_after_the_primary_was_written() {
    let counters = Counters::default();
    let _guard = metrics::set_default_local_recorder(&counters);
    let pair = pair(None).await;
    pair.block_mirror();
    let key = Path::from("blocked/a");
    let error = pair.primary.put(&key, "v1").await.unwrap_err();
    assert!(
        matches!(&error, ObjectStoreError::Mirror { disk, .. } if disk == "primary"),
        "{error:?}"
    );
    let response = kxed_core::AppErr::from(error);
    assert_eq!(response.status(), 500);
    assert_eq!(response.code(), Some("object_store_mirror_failed"));
    assert_eq!(read(&pair.primary, &key).await.unwrap().as_ref(), b"v1");
    assert!(read(&pair.backup, &key).await.is_none());
    assert_eq!(counters.value(FAILURES), 1);

    let source = Path::from("src");
    pair.primary.put(&source, "v2").await.unwrap();
    let copy = pair.primary.copy(&source, &key).await.unwrap_err();
    assert!(matches!(copy, ObjectStoreError::Mirror { .. }), "{copy:?}");
    let rename = pair.primary.rename(&source, &key).await.unwrap_err();
    assert!(
        matches!(rename, ObjectStoreError::Mirror { .. }),
        "{rename:?}"
    );
    assert_eq!(read(&pair.primary, &key).await.unwrap().as_ref(), b"v2");
    let mut writer = pair.primary.writer(&key).await.unwrap();
    writer.write(Bytes::from_static(b"v3")).await.unwrap();
    let finish = writer.finish().await.unwrap_err();
    assert!(
        matches!(finish, ObjectStoreError::Mirror { .. }),
        "{finish:?}"
    );
    assert_eq!(read(&pair.primary, &key).await.unwrap().as_ref(), b"v3");
    assert_eq!(counters.value(FAILURES), 4);

    pair.unblock_mirror();
    pair.primary.put(&key, "v4").await.unwrap();
    assert_eq!(read(&pair.backup, &key).await.unwrap().as_ref(), b"v4");
    assert_eq!(counters.value(FAILURES), 4);
    pair.finish().await;
}

/// `warn`：镜像失败只写 warn 并计数，调用方得到成功，主存储已写入，镜像缺这次写入且不自动补齐。
#[tokio::test]
async fn the_warn_policy_counts_the_failure_and_returns_success() {
    let counters = Counters::default();
    let _guard = metrics::set_default_local_recorder(&counters);
    let pair = pair(Some("warn")).await;
    pair.block_mirror();
    let key = Path::from("blocked/a");
    pair.primary.put(&key, "v1").await.unwrap();
    assert_eq!(read(&pair.primary, &key).await.unwrap().as_ref(), b"v1");
    assert!(read(&pair.backup, &key).await.is_none());
    let moved = Path::from("blocked/b");
    pair.primary.copy(&key, &moved).await.unwrap();
    pair.primary
        .rename(&moved, &Path::from("blocked/c"))
        .await
        .unwrap();
    let mut writer = pair.primary.writer(&Path::from("blocked/w")).await.unwrap();
    writer.write(Bytes::from_static(b"w")).await.unwrap();
    writer.finish().await.unwrap();
    assert_eq!(counters.value(FAILURES), 4);
    pair.finish().await;
}
/// 8 MiB 以内的镜像复制先按对象大小取读缓冲额度：额度被占满时 `copy` 在主存储复制后得到 `Busy`（`fail` 下包成 `Mirror`），额度归还后成功。
#[tokio::test]
async fn mirror_replication_waits_for_the_read_budget() {
    let primary = tempfile::tempdir().unwrap();
    let backup = tempfile::tempdir().unwrap();
    let mut running = PluginHarness::new()
        .config_override("object_store.read_buffer_bytes", 1_048_576)
        .config_override("object_store.default", "primary")
        .config_override(
            "object_store.disks.primary.local.root",
            primary.path().display().to_string(),
        )
        .config_override(
            "object_store.disks.backup.local.root",
            backup.path().display().to_string(),
        )
        .config_override("object_store.disks.primary.mirror_to", "backup")
        .plugin(ObjectStorePlugin::new())
        .boot()
        .await
        .unwrap();
    let store = running.state::<ObjectStoreClient>().unwrap();
    let impatient = (*store)
        .clone()
        .with_timeout(std::time::Duration::from_millis(100));
    let (a, b) = (Path::from("a"), Path::from("b"));
    store.put(&a, vec![7u8; 512 * 1024]).await.unwrap();
    let first = store.reader(&a).await.unwrap().with_chunk_size(512 * 1024);
    let mut first = first;
    let held = first.next_chunk().await.unwrap();
    assert!(held.is_some());
    // 读者交出的段仍占 512 KiB，再复制 768 KiB 的对象需要的额度超过剩余。
    let big = Path::from("big");
    store.put(&big, vec![1u8; 768 * 1024]).await.unwrap();
    let busy = impatient.copy(&big, &b).await.unwrap_err();
    assert!(
        matches!(&busy, ObjectStoreError::Mirror { source, .. } if matches!(**source, ObjectStoreError::Busy)),
        "{busy:?}"
    );
    drop(first);
    store.copy(&big, &b).await.unwrap();
    running.shutdown().await.unwrap();
}
