//! 镜像暂时写不进时在这次调用内有界重试：重试期间恢复的写入成功、镜像与主存储一致，不计失败；一直写不进时重试用尽才失败，只计一次。
//! 重试写的是主存储的当前内容，期间同 key 的较新写入不会被旧内容覆盖。

use crate::logs::Logs;
use crate::mirror::{pair, read, Counters, Pair, FAILURES};
use kxed_core::testing::EVENT_LIMIT;
use kxed_plugins::object_store::object_store::path::Path;
use kxed_plugins::object_store::object_store::ObjectStoreExt;
use kxed_plugins::object_store::ObjectStoreError;
use tokio::task::JoinHandle;
use tracing::Level;

const RETRYING: &str = "mirror write failed, retrying";
/// 与 `src/store/mirror/mod.rs` 的重试间隔个数一致。
const RETRIES: usize = 3;

/// 第一次镜像写失败、进入重试之后才让镜像恢复；写入在这之前就结束说明没有重试。
async fn unblock_once_retrying(
    pair: &Pair,
    logs: &Logs,
    write: &JoinHandle<Result<(), ObjectStoreError>>,
) {
    until_retrying(logs, write).await;
    pair.unblock_mirror();
}

async fn until_retrying(logs: &Logs, write: &JoinHandle<Result<(), ObjectStoreError>>) {
    tokio::time::timeout(EVENT_LIMIT, async {
        while !logs.any(Level::DEBUG, RETRYING) {
            assert!(
                !write.is_finished(),
                "the mirror write ended without retrying"
            );
            tokio::task::yield_now().await;
        }
    })
    .await
    .expect("the mirror write retries within EVENT_LIMIT");
}

#[tokio::test]
async fn a_mirror_that_recovers_while_retrying_converges_without_counting_a_failure() {
    let counters = Counters::default();
    let _metrics = metrics::set_default_local_recorder(&counters);
    let logs = Logs::default();
    let _logs = logs.install();
    let pair = pair(None).await;
    pair.block_mirror();
    let key = Path::from("blocked/a");
    let (primary, written) = (pair.primary.clone(), key.clone());
    let write = tokio::spawn(async move { primary.put(&written, "v1").await.map(drop) });
    unblock_once_retrying(&pair, &logs, &write).await;
    tokio::time::timeout(EVENT_LIMIT, write)
        .await
        .expect("the retried write ends within EVENT_LIMIT")
        .unwrap()
        .expect("the retried mirror write succeeds");
    assert_eq!(read(&pair.primary, &key).await.unwrap().as_ref(), b"v1");
    assert_eq!(read(&pair.backup, &key).await.unwrap().as_ref(), b"v1");
    assert_eq!(counters.value(FAILURES), 0);
    pair.finish().await;
}

/// 重试期间主存储里同一个 key 已换成较新的内容：重试写的是主存储的当前内容，不把本次的旧内容盖进镜像。
#[tokio::test]
async fn a_retried_put_mirrors_what_the_primary_holds_now() {
    let logs = Logs::default();
    let _logs = logs.install();
    let pair = pair(None).await;
    pair.block_mirror();
    let key = Path::from("blocked/a");
    let (primary, written) = (pair.primary.clone(), key.clone());
    let write = tokio::spawn(async move { primary.put(&written, "v1").await.map(drop) });
    until_retrying(&logs, &write).await;
    pair.primary.store().put(&key, "v2".into()).await.unwrap();
    pair.unblock_mirror();
    tokio::time::timeout(EVENT_LIMIT, write)
        .await
        .expect("the retried write ends within EVENT_LIMIT")
        .unwrap()
        .expect("the retried mirror write succeeds");
    assert_eq!(read(&pair.primary, &key).await.unwrap().as_ref(), b"v2");
    assert_eq!(read(&pair.backup, &key).await.unwrap().as_ref(), b"v2");
    pair.finish().await;
}

#[tokio::test]
async fn a_mirror_that_stays_down_fails_once_the_retries_run_out() {
    let counters = Counters::default();
    let _metrics = metrics::set_default_local_recorder(&counters);
    let logs = Logs::default();
    let _logs = logs.install();
    let pair = pair(None).await;
    pair.block_mirror();
    let key = Path::from("blocked/a");
    let error = pair.primary.put(&key, "v1").await.unwrap_err();
    assert!(
        matches!(error, ObjectStoreError::Mirror { .. }),
        "{error:?}"
    );
    let retries = logs.at(Level::DEBUG);
    let retries = retries.iter().filter(|text| text.contains(RETRYING));
    assert_eq!(retries.count(), RETRIES);
    assert_eq!(counters.value(FAILURES), 1);
    pair.finish().await;
}
