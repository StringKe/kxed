use super::pause_scenario::{Paused, EXCLUSIVE, PAUSE};
use super::support::{admission, claim, Fixture};
use fred::interfaces::ClientLike;
use kxed_runtime::task::storage::{Inspection, TaskStore};
use kxed_runtime::task::TaskStatus;
use std::sync::Arc;
use std::time::Duration;

#[tokio::test(flavor = "multi_thread", worker_threads = 4)]
#[ignore = "requires dedicated KXED_TEST_TASK_REDIS_CONTAINER and KXED_TEST_TASK_REDIS_URL"]
async fn cancelled_calls_during_pause_do_not_hide_terminal_records() {
    let container =
        super::pause_scenario::container("KXED_TEST_TASK_REDIS_CONTAINER", "kxed-task-");
    let fixture = Fixture::new().await;
    super::pause_scenario::run(
        Arc::new(fixture.store.clone()),
        Arc::new(fixture.reconnect().await),
        admission,
        claim(1),
        async || {
            let _paused = Paused::new(&container);
            tokio::time::sleep(PAUSE).await;
        },
    )
    .await;
    fixture.close().await;
}

/// `CLIENT PAUSE ALL` 由服务端挂起全部命令、到期自动恢复，与 `docker pause` 冻结整个进程对照同一场景。
#[tokio::test(flavor = "multi_thread", worker_threads = 4)]
#[ignore = "requires KXED_TEST_TASK_REDIS_URL"]
async fn cancelled_calls_during_client_pause_do_not_hide_terminal_records() {
    let fixture = Fixture::new().await;
    let client = fixture.client.clone();
    super::pause_scenario::run(
        Arc::new(fixture.store.clone()),
        Arc::new(fixture.reconnect().await),
        admission,
        claim(1),
        async || {
            let millis = PAUSE.as_millis().to_string();
            let args = vec!["PAUSE", millis.as_str(), "ALL"];
            let _: String = client.custom(fred::cmd!("CLIENT"), args).await.unwrap();
            tokio::time::sleep(PAUSE).await;
        },
    )
    .await;
    fixture.close().await;
}

/// 冻结超过保留期但在宽限期内：恢复后每条记录都读成 `Expired`，不能变成 `Absent`，宽限期内的回收也不删除它们。
#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
#[ignore = "requires dedicated KXED_TEST_TASK_REDIS_CONTAINER and KXED_TEST_TASK_REDIS_URL"]
async fn records_expiring_during_a_long_freeze_read_as_expired() {
    let container =
        super::pause_scenario::container("KXED_TEST_TASK_REDIS_CONTAINER", "kxed-task-");
    let _exclusive = EXCLUSIVE.lock().await;
    let fixture = Fixture::new().await;
    let retention = Duration::from_secs(3);
    let mut ids = Vec::new();
    for _ in 0..8 {
        fixture.store.admit(admission()).await.unwrap();
    }
    while ids.len() < 8 {
        for task in fixture.store.claim(claim(1)).await.unwrap() {
            let lease = task.lease.unwrap();
            let finish =
                fixture
                    .store
                    .finish(lease, TaskStatus::Succeeded, "done".into(), retention);
            assert!(finish.await.unwrap());
            ids.push(lease.id);
        }
    }
    {
        let _paused = Paused::new(&container);
        tokio::time::sleep(Duration::from_secs(8)).await;
    }
    super::support::until(async || fixture.store.health().await.is_ok()).await;
    let grace = Duration::from_secs(60);
    assert_eq!(fixture.store.prune(64, grace).await.unwrap(), 0);
    for id in ids {
        let inspection = fixture.store.inspect(id).await.unwrap();
        assert!(
            matches!(inspection, Inspection::Expired { .. }),
            "{id} is not Expired"
        );
    }
    fixture.close().await;
}
