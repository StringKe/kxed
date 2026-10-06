use super::service_support::UNTESTED_LEASE;
use super::support::{admission, claim, row_lock_fixture, DatabaseFixture};
use bytes::Bytes;
use kxed_core::audit::Actor;
use kxed_task::storage::{
    SqlTaskStore, SqlTaskStoreConfig, TaskCheckpoint, TaskLease, TaskStore, TaskStoreError,
};
use kxed_task::{TaskId, TaskStatus};
use sea_orm::{ConnectionTrait, DatabaseTransaction, DbBackend, TransactionTrait};
use std::time::Duration;
use tokio::task::JoinHandle;
use tokio::time::Instant;

const RETENTION: Duration = Duration::from_secs(60);
/// 让被行锁挡住的写入确实进入等待；远小于 5s 的锁等待上限。
const SETTLE: Duration = Duration::from_millis(300);

/// 有行锁的后端都满足这些合同；MySQL 经 group commit 执行，PostgreSQL 与 TiDB 逐项提交。
async fn store(fixture: &DatabaseFixture, max_connections: u32) -> SqlTaskStore {
    SqlTaskStore::connect(&SqlTaskStoreConfig {
        url: fixture.url.clone().into(),
        namespace: fixture.namespace.clone(),
        max_connections,
        ..Default::default()
    })
    .await
    .unwrap()
}

/// MySQL（不含 TiDB）的接纳、检查点与结算在 group commit 里合批。
async fn grouped(fixture: &DatabaseFixture) -> bool {
    if fixture.database.get_database_backend() != DbBackend::MySql {
        return false;
    }
    let row = fixture
        .database
        .query_one_raw(sea_orm::Statement::from_string(
            DbBackend::MySql,
            "SELECT VERSION() AS version",
        ))
        .await
        .unwrap()
        .unwrap();
    !row.try_get::<String>("", "version")
        .unwrap()
        .contains("TiDB")
}

async fn leases(store: &SqlTaskStore, count: usize) -> Vec<TaskLease> {
    for _ in 0..count {
        store.admit(admission()).await.unwrap();
    }
    let mut leases = Vec::new();
    while leases.len() < count {
        let mut request = claim(1);
        request.lease_for = UNTESTED_LEASE;
        let claimed = store.claim(request).await.unwrap();
        leases.extend(claimed.into_iter().map(|task| task.lease.unwrap()));
    }
    leases
}

/// 外部事务对记录取行锁，挡住对这一行的写入，直到回滚。
async fn lock_row(fixture: &DatabaseFixture, id: TaskId) -> DatabaseTransaction {
    let held = fixture.database.begin().await.unwrap();
    let statement = format!(
        "SELECT id FROM kxed_task_records WHERE namespace = '{}' AND id = '{id}' FOR UPDATE",
        fixture.namespace
    );
    held.execute_unprepared(&statement).await.unwrap();
    held
}

fn checkpoint() -> TaskCheckpoint {
    TaskCheckpoint {
        input: Bytes::from_static(b"checkpoint"),
        due_unix_millis: 0,
        status: TaskStatus::Running,
        attempt: 1,
        sequence: 1,
    }
}

fn spawn_checkpoint(
    store: &SqlTaskStore,
    lease: TaskLease,
) -> JoinHandle<Result<bool, TaskStoreError>> {
    let store = store.clone();
    tokio::spawn(async move { store.checkpoint(lease, checkpoint()).await })
}

fn spawn_finish(
    store: &SqlTaskStore,
    lease: TaskLease,
) -> JoinHandle<Result<bool, TaskStoreError>> {
    let store = store.clone();
    tokio::spawn(async move {
        let result = Bytes::from_static(b"done");
        store
            .finish(lease, TaskStatus::Succeeded, result, RETENTION)
            .await
    })
}

async fn status(store: &SqlTaskStore, id: TaskId) -> Option<TaskStatus> {
    store.get(id).await.unwrap().map(|record| record.status)
}

/// 两条连接的池只有一条批次通道：被行锁挡住的检查点占住它，其后的写入合进下一批。
/// 同批里租约已失效的结算只让自己返回 false，同批的结算与接纳照常提交。
#[tokio::test]
#[ignore = "requires KXED_TEST_TASK_DATABASE_URL (PostgreSQL, MySQL or TiDB)"]
async fn a_stale_finish_leaves_the_rest_of_its_batch_committed() {
    let fixture = row_lock_fixture().await;
    let store = store(&fixture, 2).await;
    let leases = leases(&store, 2).await;
    let held = lock_row(&fixture, leases[0].id).await;
    let stalled = spawn_checkpoint(&store, leases[0]);
    tokio::time::sleep(SETTLE).await;
    let stale = TaskLease {
        generation: leases[1].generation + 1,
        ..leases[1]
    };
    let stale = spawn_finish(&store, stale);
    let finished = spawn_finish(&store, leases[1]);
    let admitted = {
        let store = store.clone();
        tokio::spawn(async move { store.admit(admission()).await })
    };
    tokio::time::sleep(SETTLE).await;
    held.rollback().await.unwrap();
    assert_eq!(stalled.await.unwrap(), Ok(true));
    assert_eq!(stale.await.unwrap(), Ok(false));
    assert_eq!(finished.await.unwrap(), Ok(true));
    let admitted = admitted.await.unwrap().unwrap();
    assert_eq!(
        status(&store, leases[1].id).await,
        Some(TaskStatus::Succeeded)
    );
    assert_eq!(status(&store, admitted).await, Some(TaskStatus::Queued));
    store.close().await.unwrap();
}

/// 多条批次通道并发提交交叉顺序的检查点与结算：全部生效，结束后没有残留的行锁。
#[tokio::test]
#[ignore = "requires KXED_TEST_TASK_DATABASE_URL (PostgreSQL, MySQL or TiDB)"]
async fn crossing_batches_commit_without_leftover_locks() {
    let fixture = row_lock_fixture().await;
    let store = store(&fixture, 8).await;
    let leases = leases(&store, 48).await;
    let mut writes = Vec::new();
    for (index, lease) in leases.iter().enumerate() {
        let (store, lease) = (store.clone(), *lease);
        // 相邻任务的写入次序相反，并发批次各自拿到的行在提交顺序上交叉。
        let reversed = index % 2 == 1;
        writes.push(tokio::spawn(async move {
            if reversed {
                tokio::task::yield_now().await;
            }
            let checkpointed = store.checkpoint(lease, checkpoint()).await;
            let finished = store
                .finish(lease, TaskStatus::Succeeded, Bytes::new(), RETENTION)
                .await;
            (checkpointed, finished)
        }));
    }
    for write in writes {
        assert_eq!(write.await.unwrap(), (Ok(true), Ok(true)));
    }
    for lease in &leases {
        assert_eq!(status(&store, lease.id).await, Some(TaskStatus::Succeeded));
    }
    let probe = fixture.database.begin().await.unwrap();
    let statement = format!(
        "SELECT id FROM kxed_task_records WHERE namespace = '{}' FOR UPDATE NOWAIT",
        fixture.namespace
    );
    probe
        .execute_unprepared(&statement)
        .await
        .expect("no row lock outlives its batch");
    probe.rollback().await.unwrap();
    store.close().await.unwrap();
}

/// 一项等行锁超时让批次回滚后，同批其余写入逐项重做并成功，不以 `Unavailable` 返回给调用方。
#[tokio::test]
#[ignore = "requires KXED_TEST_TASK_DATABASE_URL (PostgreSQL, MySQL or TiDB)"]
async fn a_rolled_back_batch_is_redone_item_by_item() {
    let fixture = row_lock_fixture().await;
    let store = store(&fixture, 2).await;
    let leases = leases(&store, 4).await;
    let gate = lock_row(&fixture, leases[0].id).await;
    let stalled = spawn_checkpoint(&store, leases[0]);
    tokio::time::sleep(SETTLE).await;
    // 第二把锁持有超过 5s 的锁等待上限，挡住下一批里的检查点直到它超时。
    let timeout = lock_row(&fixture, leases[1].id).await;
    let blocked = spawn_checkpoint(&store, leases[1]);
    let neighbours = [
        spawn_finish(&store, leases[2]),
        spawn_finish(&store, leases[3]),
    ];
    tokio::time::sleep(SETTLE).await;
    gate.rollback().await.unwrap();
    assert_eq!(stalled.await.unwrap(), Ok(true));
    tokio::time::sleep(Duration::from_secs(6)).await;
    timeout.rollback().await.unwrap();
    for neighbour in neighbours {
        assert_eq!(neighbour.await.unwrap(), Ok(true));
    }
    let blocked = blocked.await.unwrap();
    assert!(
        matches!(
            blocked,
            Ok(true) | Err(TaskStoreError::Unavailable | TaskStoreError::CommitUnknown(_))
        ),
        "{blocked:?}"
    );
    for lease in &leases[2..] {
        assert_eq!(status(&store, lease.id).await, Some(TaskStatus::Succeeded));
    }
    store.close().await.unwrap();
}

/// 批次通道被占住时到期的接纳从未开始执行：返回 `Overloaded`，之后也不会写入。
#[tokio::test]
#[ignore = "requires KXED_TEST_TASK_DATABASE_URL (PostgreSQL, MySQL or TiDB)"]
async fn an_admit_expiring_before_its_batch_starts_is_overloaded_and_never_written() {
    let fixture = row_lock_fixture().await;
    let grouped = grouped(&fixture).await;
    let store = store(&fixture, 2).await;
    let leases = leases(&store, 1).await;
    let held = lock_row(&fixture, leases[0].id).await;
    let stalled = spawn_checkpoint(&store, leases[0]);
    tokio::time::sleep(SETTLE).await;
    let task = admission();
    let deadline = Instant::now() + Duration::from_millis(200);
    let admitted = store.admit_within(task.clone(), deadline).await;
    held.rollback().await.unwrap();
    assert_eq!(stalled.await.unwrap(), Ok(true));
    let barrier = store.admit(admission()).await.unwrap();
    assert!(store.get(barrier).await.unwrap().is_some());
    match admitted {
        Err(TaskStoreError::Overloaded) => assert!(store.get(task.id).await.unwrap().is_none()),
        // 逐项提交的后端另有空闲连接，接纳不排在被挡住的检查点之后。
        Ok(id) if !grouped => assert!(store.get(id).await.unwrap().is_some()),
        other => panic!("grouped={grouped} {other:?}"),
    }
    store.close().await.unwrap();
}

/// 有行锁的后端不经进程内写闸：一个取消卡在行锁上时，另一行的取消照常完成。
#[tokio::test]
#[ignore = "requires KXED_TEST_TASK_DATABASE_URL (PostgreSQL, MySQL or TiDB)"]
async fn a_write_blocked_on_a_row_lock_does_not_hold_other_writes() {
    let fixture = row_lock_fixture().await;
    let store = store(&fixture, 4).await;
    let first = store.admit(admission()).await.unwrap();
    let second = store.admit(admission()).await.unwrap();
    let held = lock_row(&fixture, first).await;
    let blocked = {
        let store = store.clone();
        tokio::spawn(async move {
            store
                .cancel(first, Bytes::new(), RETENTION, Actor::system())
                .await
        })
    };
    tokio::time::sleep(SETTLE).await;
    let other = store.cancel(second, Bytes::new(), RETENTION, Actor::system());
    let other = tokio::time::timeout(Duration::from_secs(2), other)
        .await
        .expect("a cancel on another row must not queue behind the blocked one");
    assert_eq!(other, Ok(Some(TaskStatus::Cancelled)));
    assert!(!blocked.is_finished());
    held.rollback().await.unwrap();
    assert_eq!(blocked.await.unwrap(), Ok(Some(TaskStatus::Cancelled)));
    store.close().await.unwrap();
}
