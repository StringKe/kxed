//! RustFS 上的 `mirror_to`：`primary` 与 `backup` 两个 disk 连同一个 bucket、各占一个前缀，`primary` 镜像到 `backup`；
//! put、copy、rename、delete 都同步到镜像前缀，镜像写失败计入 `kxed_object_store_mirror_failure_total{disk}`。

use super::disks::disk_on_the_bucket;
use super::{harness, required, SERIAL};
use kxed_core::AppCtx;
use kxed_plugin_object_store::{
    AppCtxObjectStore, ObjectPath as Path, ObjectStoreClient, ObjectStoreError, MAX_LIST_PAGE,
};
use metrics::{Counter, Gauge, Histogram, Key, KeyName, Metadata, Recorder, SharedString, Unit};
use std::collections::BTreeMap;
use std::sync::atomic::{AtomicU64, Ordering};
use std::sync::{Arc, Mutex};
use std::time::Duration;

const PREFIX: &str = "kxed-test/object-store/mirror";
const FAILURES: &str = "kxed_object_store_mirror_failure_total{disk=primary}";
/// 镜像复制 8 MiB 以内的对象先按大小取读缓冲额度，额度被占住时在这个期限后得到 `Busy`。
const BUDGET_WAIT: Duration = Duration::from_secs(1);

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

/// 缺省存储没有前缀，按完整 key 看到两个 disk 写下的对象。
async fn clear(default: &ObjectStoreClient) {
    let stale = default
        .list(Some(&Path::from(PREFIX)), None, MAX_LIST_PAGE)
        .await
        .unwrap();
    for meta in stale.objects {
        default.delete(&meta.location).await.unwrap();
    }
}

fn mirrored(key: &str) -> Path {
    Path::from(format!("{PREFIX}/backup/{key}"))
}

#[tokio::test]
#[ignore = "needs an S3-compatible endpoint: set KXED_TEST_S3_ENDPOINT and its credentials"]
async fn writes_reach_the_mirror_prefix_and_mirror_failures_are_counted() {
    let _serial = SERIAL.lock().await;
    let counters = Counters::default();
    let _metrics = metrics::set_default_local_recorder(&counters);
    let bucket = required("KXED_TEST_S3_BUCKET");
    let mut configured =
        harness(bucket.clone()).config_override("object_store.read_buffer_bytes", 1_048_576);
    for disk in ["primary", "backup"] {
        configured = disk_on_the_bucket(configured, disk, &bucket, &format!("{PREFIX}/{disk}"));
    }
    let mut running = configured
        .config_override("object_store.disks.primary.mirror_to", "backup")
        .boot()
        .await
        .expect("every disk passes the readiness probe");
    let ctx = AppCtx::new(running.app_state());
    let primary = ctx.object_store_of("primary").unwrap();
    let default = ctx.object_store().unwrap();
    clear(&default).await;

    let (a, b, c) = (
        Path::from("a.txt"),
        Path::from("b.txt"),
        Path::from("c.txt"),
    );
    primary.put(&a, "alpha").await.unwrap();
    assert_eq!(
        default.get(&mirrored("a.txt")).await.unwrap().as_ref(),
        b"alpha"
    );
    primary.copy(&a, &b).await.unwrap();
    assert_eq!(
        default.get(&mirrored("b.txt")).await.unwrap().as_ref(),
        b"alpha"
    );
    primary.rename(&b, &c).await.unwrap();
    assert_eq!(
        default.get(&mirrored("c.txt")).await.unwrap().as_ref(),
        b"alpha"
    );
    assert!(!default.exists(&mirrored("b.txt")).await.unwrap());
    primary.delete(&a).await.unwrap();
    assert!(!default.exists(&mirrored("a.txt")).await.unwrap());
    assert_eq!(counters.value(FAILURES), 0);

    let waiting = (*primary).clone().with_timeout(BUDGET_WAIT);
    let held = Path::from("held.bin");
    waiting.put(&held, vec![7u8; 512 * 1024]).await.unwrap();
    let mut reader = waiting
        .reader(&held)
        .await
        .unwrap()
        .with_chunk_size(512 * 1024);
    assert!(reader.next_chunk().await.unwrap().is_some());
    let (big, copied) = (Path::from("big.bin"), Path::from("big-copy.bin"));
    waiting.put(&big, vec![1u8; 768 * 1024]).await.unwrap();
    let busy = waiting.copy(&big, &copied).await.unwrap_err();
    assert!(
        matches!(&busy, ObjectStoreError::Mirror { source, .. } if matches!(**source, ObjectStoreError::Busy)),
        "{busy:?}"
    );
    assert!(primary.exists(&copied).await.unwrap());
    assert!(!default.exists(&mirrored("big-copy.bin")).await.unwrap());
    assert_eq!(counters.value(FAILURES), 1);
    drop(reader);
    waiting.copy(&big, &copied).await.unwrap();
    assert_eq!(
        default.head(&mirrored("big-copy.bin")).await.unwrap().size,
        768 * 1024
    );
    assert_eq!(counters.value(FAILURES), 1);

    clear(&default).await;
    running.shutdown().await.unwrap();
}
