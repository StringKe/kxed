use bytes::Bytes;
use kxed_core::plugin::{Plugin, ProcessLocalProbe};
use kxed_core::testing::{PluginHarness, RunningPluginHarness};
use kxed_core::{AppCtx, ConfigLoader};
use kxed_plugin_object_store::object_store::path::Path;
use kxed_plugin_object_store::{
    AppCtxObjectStore, ObjectStoreClient, ObjectStoreError, ObjectStoreMirrorPolicy,
    ObjectStorePlugin,
};
use metrics::{Counter, Gauge, Histogram, Key, KeyName, Metadata, Recorder, SharedString, Unit};
use serde_json::Value;
use std::collections::BTreeMap;
use std::sync::atomic::{AtomicU64, Ordering};
use std::sync::{Arc, Mutex};

const FAILURES: &str = "kxed_object_store_mirror_failure_total{disk=primary}";

/// 按 `name{label=value}` 记下计数器的本地 recorder，只对安装它的线程生效。
#[derive(Default)]
struct Counters(Mutex<BTreeMap<String, Arc<AtomicU64>>>);

impl Counters {
    fn value(&self, name: &str) -> u64 {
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

struct Pair {
    primary: Arc<ObjectStoreClient>,
    backup: Arc<ObjectStoreClient>,
    primary_root: tempfile::TempDir,
    backup_root: tempfile::TempDir,
    running: RunningPluginHarness,
}

/// `primary` 镜像到 `backup`，两个 disk 各用一个本机目录；`policy` 为 `None` 时不写 `mirror_policy`。
async fn pair(policy: Option<&str>) -> Pair {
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
    fn block_mirror(&self) {
        std::fs::write(self.backup_root.path().join("blocked"), "file").unwrap();
    }

    async fn finish(mut self) {
        self.running.shutdown().await.unwrap();
        drop((self.primary_root, self.backup_root));
    }
}

async fn read(store: &ObjectStoreClient, key: &Path) -> Option<Bytes> {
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

/// 主存储失败时不碰镜像：主存储没有的对象删除返回 NotFound，镜像里同名对象原样保留。
#[tokio::test]
async fn a_primary_failure_leaves_the_mirror_untouched() {
    let pair = pair(None).await;
    let key = Path::from("kept");
    pair.backup.put(&key, "mirror-only").await.unwrap();
    let error = pair.primary.delete(&key).await.unwrap_err();
    assert!(error.is_not_found(), "{error:?}");
    assert_eq!(
        read(&pair.backup, &key).await.unwrap().as_ref(),
        b"mirror-only"
    );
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

    std::fs::remove_file(pair.backup_root.path().join("blocked")).unwrap();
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

fn mirror_overrides(extra: &[(&str, Value)]) -> Vec<(String, Value)> {
    let mut overrides = vec![
        ("object_store.disks.a.prefix".to_owned(), Value::from("p")),
        ("object_store.disks.b.prefix".to_owned(), Value::from("p")),
    ];
    overrides.extend(
        extra
            .iter()
            .map(|(key, value)| (format!("object_store.disks.{key}"), value.clone())),
    );
    overrides
}

/// 预检与 start 对同一份错误的镜像配置给出同一条配置错误。
#[tokio::test]
async fn invalid_mirror_settings_fail_the_check_and_the_start_alike() {
    let cases: Vec<(Vec<(&str, Value)>, &str)> = vec![
        (vec![("a.mirror_to", "ghost".into())], "does not configure"),
        (vec![("a.mirror_to", "a".into())], "cannot mirror to itself"),
        (
            vec![("a.mirror_policy", "warn".into())],
            "needs disks.a.mirror_to",
        ),
        (
            vec![("a.mirror_to", "b".into()), ("a.read_only", true.into())],
            "remove read_only",
        ),
        (
            vec![("a.mirror_to", "b".into()), ("b.read_only", true.into())],
            "the target is read_only",
        ),
        (
            vec![("a.mirror_to", "b".into()), ("b.mirror_to", "a".into())],
            "cannot chain",
        ),
        (
            vec![
                ("a.mirror_to", "b".into()),
                ("a.mirror_policy", "bogus".into()),
            ],
            "`fail` or `warn`",
        ),
    ];
    for (extra, expected) in cases {
        let overrides = mirror_overrides(&extra);
        let mut loader = ConfigLoader::testing();
        for (path, value) in &overrides {
            loader = loader.with_override(path, value.clone()).unwrap();
        }
        let probe = ProcessLocalProbe::new(loader.load().unwrap(), Vec::new());
        let checked = ObjectStorePlugin::memory()
            .check_config(&probe)
            .expect_err("the config check rejects it")
            .to_string();
        assert!(checked.contains(expected), "{expected}: {checked}");
        let mut harness = PluginHarness::new();
        for (path, value) in &overrides {
            harness = harness.config_override(path, value.clone());
        }
        let error = harness
            .plugin(ObjectStorePlugin::memory())
            .boot()
            .await
            .err()
            .expect("start rejects it");
        assert!(error.to_string().contains(expected), "{expected}: {error}");
        assert!(error.is_configuration(), "{error}");
    }
    assert_eq!(
        ObjectStoreMirrorPolicy::default(),
        ObjectStoreMirrorPolicy::Fail
    );
}
