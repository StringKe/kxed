//! 服务器内存策略：可逐出的实例拒绝连接与健康检查；noeviction 写满时提交有界失败、确定未写入，腾出内存后同一个 store 不重连就恢复。

use super::server::{round_image, Server};
use super::support::{admission, claim, Fixture};
use fred::interfaces::KeysInterface;
use kxed_core::testing::EVENT_LIMIT;
use kxed_task::storage::{
    Inspection, RedisTaskStore, RedisTaskStoreConfig, TaskStore, TaskStoreError,
};
use kxed_task::TaskStatus;
use std::time::Duration;

const MISCONFIGURED: TaskStoreError =
    TaskStoreError::BackendMisconfigured("maxmemory-policy must be noeviction");
const FILLERS: [usize; 4] = [1 << 20, 1 << 16, 1 << 12, 64];

#[tokio::test]
#[ignore = "requires KXED_TEST_TASK_REDIS_CONTAINER (task-kv round)"]
async fn an_evicting_server_is_refused_at_connect_and_by_health() {
    let server = Server::start(&round_image(), &["--maxmemory-policy", "allkeys-lru"]);
    let config = RedisTaskStoreConfig {
        url: server.url.clone().into(),
        namespace: "evicting".into(),
        ..Default::default()
    };
    assert_eq!(
        RedisTaskStore::connect(config.clone()).await.err(),
        Some(MISCONFIGURED)
    );
    server
        .cli(&["config", "set", "maxmemory-policy", "noeviction"])
        .unwrap();
    let store = RedisTaskStore::connect(config).await.unwrap();
    assert_eq!(store.health().await, Ok(()));
    server
        .cli(&["config", "set", "maxmemory-policy", "volatile-lru"])
        .unwrap();
    assert_eq!(store.health().await, Err(MISCONFIGURED));
    server
        .cli(&["config", "set", "maxmemory-policy", "noeviction"])
        .unwrap();
    assert_eq!(store.health().await, Ok(()));
    store.close().await.unwrap();
}

/// 填充键在 namespace 之外，删掉它们就是运维腾出内存；store 与连接全程不重建。
#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
#[ignore = "requires KXED_TEST_TASK_REDIS_CONTAINER (task-kv round)"]
async fn a_full_noeviction_server_fails_admissions_promptly_and_recovers_without_restart() {
    let server = Server::start(
        &round_image(),
        &["--maxmemory", "16mb", "--maxmemory-policy", "noeviction"],
    );
    let fixture = Fixture::at(server.url.clone()).await;
    fixture.store.admit(admission()).await.unwrap();
    // 命令参数先进查询缓冲再判 OOM：大块被拒后缓冲释放，余量可能仍够小写入，所以逐级缩小填充块直到 64 字节也被拒。
    let mut fillers = Vec::new();
    for size in FILLERS {
        loop {
            let key = format!("filler:{}", fillers.len());
            let value = bytes::Bytes::from(vec![b'x'; size]);
            match fixture
                .client
                .set::<(), _, _>(key.as_str(), value, None, None, false)
                .await
            {
                Ok(()) => fillers.push(key),
                Err(error) if error.details().starts_with("OOM") => break,
                Err(error) => panic!("unexpected filler error: {error:?}"),
            }
            assert!(fillers.len() < 4096, "16mb never filled up");
        }
    }

    let refused = admission();
    let admitted = tokio::time::timeout(EVENT_LIMIT, fixture.store.admit(refused.clone()))
        .await
        .expect("an admission on a full server returns instead of waiting for memory");
    assert_eq!(admitted, Err(TaskStoreError::Overloaded));
    assert!(matches!(
        fixture.store.inspect(refused.id).await.unwrap(),
        Inspection::Absent
    ));
    assert_eq!(fixture.store.health().await, Ok(()));

    let _: i64 = fixture.client.del(fillers).await.unwrap();
    let id = fixture.store.admit(refused).await.unwrap();
    let mut leased = Vec::new();
    tokio::time::timeout(EVENT_LIMIT, async {
        while leased.len() < 2 {
            let claimed = fixture.store.claim(claim(1)).await.unwrap();
            if claimed.is_empty() {
                tokio::time::sleep(Duration::from_millis(10)).await;
            }
            leased.extend(claimed);
        }
    })
    .await
    .expect("the two admitted Tasks were not both claimable after memory was freed");
    let lease = leased
        .iter()
        .find(|task| task.admission.id == id)
        .and_then(|task| task.lease)
        .unwrap();
    let finished = fixture.store.finish(
        lease,
        TaskStatus::Succeeded,
        "done".into(),
        Duration::from_secs(60),
    );
    assert!(finished.await.unwrap());
    fixture.close().await;
}
