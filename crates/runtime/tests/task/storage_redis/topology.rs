//! Redis/Valkey Cluster 与 Sentinel 真实拓扑集成测试：验证单槽位原子脚本、槽位主节点健康检查与初始化扫描、故障转移恢复。

use super::support::{Fixture, admission, claim, declaration, until};
use bytes::Bytes;
use fred::interfaces::{ClientLike, ClusterInterface, KeysInterface, LuaInterface};
use fred::prelude::{Builder, Config, ReconnectPolicy};
use kxed_core::audit::Actor;
use kxed_runtime::task::storage::{
    ControlKind, ControlRow, CronAdmission, CronAdvance, CronList, CronScan, CronStore,
    DeadLetterScan, DeadLetterStore, GraphAppendOutcome, GraphChildBatch, GraphChildEntry,
    GraphDefinition, GraphStore, Inspection, RedisTaskStore, RedisTaskStoreConfig, TaskCheckpoint,
    TaskStore, TaskStoreError,
};
use kxed_runtime::task::{ChildKey, TaskMode, TaskStatus};
use std::time::Duration;

const CLUSTER_URL: &str = "KXED_TEST_REDIS_CLUSTER_URL";
const CLUSTER_PREFIX: &str = "KXED_TEST_REDIS_CLUSTER_CONTAINER_PREFIX";
const SENTINEL_URL: &str = "KXED_TEST_REDIS_SENTINEL_URL";

/// 在单机 `task-kv` 轮次（设置 `KXED_TEST_TASK_REDIS_URL` 且未设置拓扑变量）以 `--include-ignored` 跑全集时跳过拓扑用例；单独显式调用时若缺变量则明确失败。
fn topology_env(name: &str) -> Option<String> {
    match std::env::var(name) {
        Ok(value) => Some(value),
        Err(_) if std::env::var_os("KXED_TEST_TASK_REDIS_URL").is_some() => None,
        Err(_) => panic!(
            "{name} is required; run with the matching redis-cluster or redis-sentinel compose profile"
        ),
    }
}

async fn exercise_full_store_surface(fixture: &Fixture) {
    fixture.store.health().await.unwrap();

    // 1. 普通任务：接纳、批量接纳、领取、续租、checkpoint、结算（带 follower）与查询。
    let first = admission();
    let second = admission();
    let third = admission();
    let first_id = fixture.store.admit(first.clone()).await.unwrap();
    assert_eq!(first_id, first.id);

    let batch_ids = fixture
        .store
        .admit_all(
            vec![second.clone(), third.clone()],
            tokio::time::Instant::now() + Duration::from_secs(5),
        )
        .await
        .unwrap();
    assert_eq!(batch_ids, vec![second.id, third.id]);

    let claimed = fixture.store.claim(claim(1)).await.unwrap();
    assert_eq!(claimed.len(), 3);
    let lease_first = claimed
        .iter()
        .find(|t| t.admission.id == first.id)
        .unwrap()
        .lease
        .unwrap();
    assert!(
        fixture
            .store
            .renew(lease_first, Duration::from_secs(15))
            .await
            .unwrap()
    );
    assert!(
        fixture
            .store
            .checkpoint(
                lease_first,
                TaskCheckpoint {
                    input: Bytes::from_static(b"checkpointed"),
                    due_unix_ms: 0,
                    status: TaskStatus::Running,
                    attempt: 1,
                    sequence: 1,
                },
            )
            .await
            .unwrap()
    );

    let follower = admission();
    assert!(
        fixture
            .store
            .finish_with(
                lease_first,
                TaskStatus::Succeeded,
                Bytes::from_static(b"ok"),
                Duration::from_secs(60),
                vec![follower.clone()],
            )
            .await
            .unwrap()
    );
    assert!(matches!(
        fixture.store.inspect(first.id).await.unwrap(),
        Inspection::Found(ref snapshot) if snapshot.status == TaskStatus::Succeeded
    ));
    assert!(fixture.store.get(follower.id).await.unwrap().is_some());

    // 2. 死信路径：结算为 Dead、列举、普查与清理。
    let lease_second = claimed
        .iter()
        .find(|t| t.admission.id == second.id)
        .unwrap()
        .lease
        .unwrap();
    assert!(
        fixture
            .store
            .finish(
                lease_second,
                TaskStatus::Dead,
                Bytes::from_static(b"dead"),
                Duration::from_secs(60),
            )
            .await
            .unwrap()
    );
    let dead_page = fixture
        .store
        .list_dead(DeadLetterScan {
            name: Some(declaration().name),
            after: None,
            limit: 10,
        })
        .await
        .unwrap();
    assert!(dead_page.iter().any(|item| item.id == second.id));
    assert!(!fixture.store.dead_census().await.unwrap().is_empty());
    assert_eq!(
        fixture
            .store
            .purge_dead(vec![second.id], Actor::system())
            .await
            .unwrap(),
        1
    );

    // 3. 图任务：开图、追加子任务、封口与进度读取。
    let lease_third = claimed
        .iter()
        .find(|t| t.admission.id == third.id)
        .unwrap()
        .lease
        .unwrap();
    let definition = GraphDefinition {
        mode: TaskMode::Map,
        child_type: declaration(),
        child_result_bytes: 64,
        max_children: 8,
        max_bytes: 4096,
        max_in_flight: 2,
        reorder_window: 2,
        cancelled_child_result: Bytes::from_static(b"cancelled"),
    };
    assert!(
        fixture
            .store
            .open_graph(lease_third, definition)
            .await
            .unwrap()
            .is_some()
    );
    let child = admission();
    let outcome = fixture
        .store
        .append_graph_children(GraphChildBatch {
            root: lease_third,
            children: vec![GraphChildEntry {
                ordinal: 0,
                key: ChildKey::new("child-0").unwrap(),
                task: child,
            }],
        })
        .await
        .unwrap();
    assert_eq!(outcome, GraphAppendOutcome::Inserted);
    assert!(fixture.store.seal_graph(lease_third, 1).await.unwrap());
    assert!(
        fixture
            .store
            .graph_progress(lease_third)
            .await
            .unwrap()
            .is_some()
    );
    assert!(
        fixture
            .store
            .batch_progress(third.id)
            .await
            .unwrap()
            .is_some()
    );

    // 4. Cron：注册、查询、扫描到期、推进、列举与取消。
    let cron_id = uuid::Uuid::new_v4().simple().to_string().parse().unwrap();
    let schedule = fixture
        .store
        .register_cron(CronAdmission {
            id: cron_id,
            task_type: declaration(),
            input: Bytes::from_static(b"cron-payload"),
            fingerprint: [9; 32],
            first_due_unix_ms: 0,
            actor: Actor::system(),
        })
        .await
        .unwrap();
    assert!(fixture.store.get_cron(cron_id).await.unwrap().is_some());
    let due = fixture
        .store
        .scan_cron(CronScan {
            declarations: vec![declaration()],
            limit: 10,
            excluded: Vec::new(),
        })
        .await
        .unwrap();
    assert!(
        due.schedules
            .iter()
            .any(|item| item.admission.id == cron_id)
    );
    let cron_task = admission();
    assert!(
        fixture
            .store
            .advance_cron(CronAdvance {
                id: cron_id,
                incarnation: schedule.incarnation,
                scheduled_unix_ms: 0,
                next_due_unix_ms: Some(due.now_unix_ms + 60_000),
                task: cron_task,
                admit: true,
                retention: Duration::from_secs(60),
            })
            .await
            .unwrap()
    );
    let listed = fixture
        .store
        .list_cron(CronList {
            task_type: declaration(),
            after: None,
            limit: 10,
        })
        .await
        .unwrap();
    assert!(listed.iter().any(|item| item.admission.id == cron_id));
    assert!(
        fixture
            .store
            .cancel_cron(
                cron_id,
                schedule.incarnation,
                Duration::from_secs(60),
                Actor::system()
            )
            .await
            .unwrap()
    );

    // 5. 控制行、普查与清理。
    let row = ControlRow::new(ControlKind::QueuePause, "cluster-op").with_payload("paused");
    fixture
        .store
        .put_control(row, Some(Duration::from_secs(30)))
        .await
        .unwrap();
    assert!(
        fixture
            .store
            .control_rows()
            .await
            .unwrap()
            .iter()
            .any(|item| item.name == "cluster-op")
    );
    fixture
        .store
        .delete_control(ControlKind::QueuePause, "cluster-op".to_owned())
        .await
        .unwrap();
    assert!(!fixture.store.name_census().await.unwrap().is_empty());
    assert!(!fixture.store.status_census().await.unwrap().is_empty());
    let _ = fixture.store.prune(16, Duration::ZERO).await.unwrap();
}

mod cluster {
    use super::*;

    #[tokio::test(flavor = "multi_thread", worker_threads = 2)]
    #[ignore = "needs KXED_TEST_REDIS_CLUSTER_URL and the redis-cluster compose profile"]
    async fn full_lifecycle_health_and_single_slot_placement() {
        let Some(url) = topology_env(CLUSTER_URL) else {
            return;
        };
        let fixture = Fixture::at(url).await;
        exercise_full_store_surface(&fixture).await;

        // 核对整个命名空间的键都落在 `{namespace}` 槽位对应的唯一主节点上。
        let slot = fred::util::redis_keyslot(fixture.base().as_bytes());
        let owner = fixture
            .client
            .cached_cluster_state()
            .expect("cluster client must cache slot map")
            .get_server(slot)
            .expect("slot must have an owner primary")
            .clone();
        let (cursor, keys): (String, Vec<String>) = fixture
            .client
            .with_cluster_node(owner)
            .eval(
                "return redis.call('SCAN', '0', 'MATCH', ARGV[1], 'COUNT', 1000)",
                vec![fixture.base()],
                vec![format!("{}:*", fixture.base())],
            )
            .await
            .unwrap();
        assert!(!keys.is_empty() || cursor != "0");
        for key in &keys {
            assert_eq!(fred::util::redis_keyslot(key.as_bytes()), slot, "{key}");
        }

        // 重连并关闭连接池。
        let reconnected = fixture.reconnect().await;
        reconnected.health().await.unwrap();
        reconnected.close().await.unwrap();
        fixture.close().await;
    }

    #[tokio::test(flavor = "multi_thread", worker_threads = 2)]
    #[ignore = "needs KXED_TEST_REDIS_CLUSTER_URL and the redis-cluster compose profile"]
    async fn initialize_format_detects_missing_marker_on_owner_primary() {
        let Some(url) = topology_env(CLUSTER_URL) else {
            return;
        };
        let namespace = format!("orphan-{}", uuid::Uuid::new_v4());
        let base = format!("kxed:task:{{{namespace}}}");
        let orphan_key = format!("{base}:task:orphan");

        let client = Builder::from_config(Config::from_url(&url).unwrap())
            .set_policy(ReconnectPolicy::new_exponential(0, 50, 500, 2))
            .build()
            .unwrap();
        let driver = client.connect();
        client.wait_for_connect().await.unwrap();

        let _: () = client
            .set(orphan_key.as_str(), "corrupt", None, None, false)
            .await
            .unwrap();

        let config = RedisTaskStoreConfig::default()
            .with_url(url)
            .with_namespace(namespace);
        let outcome = RedisTaskStore::connect(config).await;
        let _: i64 = client.del(orphan_key.as_str()).await.unwrap();
        client.quit().await.unwrap();
        driver.await.unwrap().unwrap();

        assert!(
            matches!(outcome, Err(TaskStoreError::CorruptRecord)),
            "cluster initialize_format must scan the owner primary and reject missing format marker"
        );
    }

    #[tokio::test(flavor = "multi_thread", worker_threads = 2)]
    #[ignore = "needs KXED_TEST_REDIS_CLUSTER_URL, KXED_TEST_REDIS_CLUSTER_CONTAINER_PREFIX and the redis-cluster compose profile"]
    async fn primary_failover_recovers_and_preserves_tasks() {
        let Some(url) = topology_env(CLUSTER_URL) else {
            return;
        };
        let Some(prefix) = topology_env(CLUSTER_PREFIX) else {
            return;
        };
        let fixture = Fixture::at(url.clone()).await;
        let before = admission();
        fixture.store.admit(before.clone()).await.unwrap();

        let slot = fred::util::redis_keyslot(fixture.base().as_bytes());
        let primary = fixture
            .client
            .cached_cluster_state()
            .expect("cluster slot map")
            .get_server(slot)
            .expect("owner primary")
            .clone();
        let container = format!("{prefix}{}", primary.port);
        let status = std::process::Command::new("docker")
            .args(["kill", &container])
            .status()
            .expect("docker CLI must be available");
        assert!(status.success(), "docker kill {container} failed");

        // 等待副本晋升为主节点并完成健康恢复与读写（同时覆盖新主节点上的 NOSCRIPT 回退）。
        until(async || fixture.store.health().await.is_ok()).await;
        let after = admission();
        let after_id = fixture.store.admit(after.clone()).await.unwrap();
        assert_eq!(after_id, after.id);
        let claimed = fixture.store.claim(claim(7)).await.unwrap();
        assert!(claimed.iter().any(|task| task.admission.id == after.id));

        let restart = std::process::Command::new("docker")
            .args(["start", &container])
            .status()
            .expect("docker CLI must be available");
        assert!(restart.success(), "docker start {container} failed");
        fixture.close().await;
    }
}

mod sentinel {
    use super::*;

    #[tokio::test(flavor = "multi_thread", worker_threads = 2)]
    #[ignore = "needs KXED_TEST_REDIS_SENTINEL_URL and the redis-sentinel compose profile"]
    async fn full_lifecycle_health_and_reconnect() {
        let Some(url) = topology_env(SENTINEL_URL) else {
            return;
        };
        let fixture = Fixture::at(url).await;
        exercise_full_store_surface(&fixture).await;
        let reconnected = fixture.reconnect().await;
        reconnected.health().await.unwrap();
        reconnected.close().await.unwrap();
        fixture.close().await;
    }
}
