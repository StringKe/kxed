use super::pause_scenario::{EXCLUSIVE, PAUSE, Paused, finished, result};
use super::support::{DatabaseFixture, admission, claim};
use kxed_core::audit::ActorIdKind;
use kxed_runtime::task::TaskStatus;
use kxed_runtime::task::storage::{SqlTaskStore, TaskStore};
use sea_orm::{ConnectOptions, Database};
use std::sync::Arc;
use std::time::Duration;

fn paused_server() -> String {
    let url = std::env::var("KXED_TEST_TASK_DATABASE_URL")
        .expect("KXED_TEST_TASK_DATABASE_URL must select the paused PostgreSQL or MySQL server");
    assert!(
        !url.starts_with("sqlite:"),
        "docker pause needs a PostgreSQL or MySQL server"
    );
    super::pause_scenario::container("KXED_TEST_TASK_DATABASE_CONTAINER", "kxed-")
}

#[tokio::test(flavor = "multi_thread", worker_threads = 4)]
#[ignore = "requires dedicated KXED_TEST_TASK_DATABASE_CONTAINER and KXED_TEST_TASK_DATABASE_URL"]
async fn cancelled_calls_during_pause_do_not_hide_terminal_records() {
    let container = paused_server();
    let fixture = DatabaseFixture::new().await;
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
}

/// 单连接且取出前不探活，冻结期间的 finish 在 BEGIN 回复前被取消；恢复后该连接上的读取仍能看到另一连接池随后提交的记录。
#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
#[ignore = "requires dedicated KXED_TEST_TASK_DATABASE_CONTAINER and KXED_TEST_TASK_DATABASE_URL"]
async fn begin_cancelled_during_pause_leaves_no_transaction_on_the_connection() {
    let container = paused_server();
    let _exclusive = EXCLUSIVE.lock().await;
    let fixture = DatabaseFixture::new().await;
    let mut options = ConnectOptions::new(&fixture.url);
    options
        .max_connections(1)
        .min_connections(1)
        .test_before_acquire(false)
        .sqlx_logging(false);
    let single = SqlTaskStore::new(
        Database::connect(options).await.unwrap(),
        &fixture.namespace,
        ActorIdKind::BigInt,
    )
    .await
    .unwrap();
    let old = finished(&fixture.store, &admission, &claim(1)).await[0];
    assert!(single.inspect(old.id).await.unwrap().found().is_some());
    {
        let _paused = Paused::new(&container);
        let finish = single.finish(
            old,
            TaskStatus::Succeeded,
            result(old.id),
            Duration::from_secs(300),
        );
        assert!(
            tokio::time::timeout(Duration::from_millis(300), finish)
                .await
                .is_err()
        );
        tokio::time::sleep(Duration::from_secs(1)).await;
    }
    assert!(single.inspect(old.id).await.unwrap().found().is_some());
    for fresh in finished(&fixture.store, &admission, &claim(1)).await {
        let snapshot = single.inspect(fresh.id).await.unwrap().found();
        assert_eq!(
            snapshot.map(|snapshot| snapshot.status),
            Some(TaskStatus::Succeeded),
            "record committed by another pool after unpause is invisible on the single connection"
        );
    }
}
