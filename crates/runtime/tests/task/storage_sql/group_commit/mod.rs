use super::row_lock::{enqueued, RowLock};
use super::service_support::UNTESTED_LEASE;
use super::support::{admission, claim, row_lock_fixture, DatabaseFixture};
use bytes::Bytes;
use kxed_core::audit::Actor;
use kxed_runtime::task::storage::{
    SqlTaskStore, SqlTaskStoreConfig, TaskCheckpoint, TaskLease, TaskStore, TaskStoreError,
};
use kxed_runtime::task::{TaskId, TaskStatus};
use sea_orm::{ConnectionTrait, DbBackend, TransactionTrait};
use std::time::Duration;
use tokio::task::JoinHandle;
use tokio::time::Instant;

mod abandoned;
mod releases;

const RETENTION: Duration = Duration::from_secs(60);
/// 远低于 5s 的锁等待上限：分组提交的后端上，批次通道被行锁占住期间接纳必定到期。
const ADMIT_DEADLINE: Duration = Duration::from_secs(1);

/// 有行锁的后端都满足这些合同。TiDB 只有交还租约时使用组提交。
async fn store(fixture: &DatabaseFixture, max_connections: u32) -> SqlTaskStore {
    SqlTaskStore::connect(
        &SqlTaskStoreConfig::default()
            .with_url(fixture.url.clone())
            .with_namespace(fixture.namespace.clone())
            .with_max_connections(max_connections),
    )
    .await
    .unwrap()
}

/// MySQL（不含 TiDB）的接纳、检查点、租约交还与结算在 group commit 里合批。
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

fn checkpoint() -> TaskCheckpoint {
    TaskCheckpoint {
        input: Bytes::from_static(b"checkpoint"),
        due_unix_ms: 0,
        status: TaskStatus::Running,
        attempt: 1,
        sequence: 1,
    }
}

#[tokio::test]
#[ignore = "requires KXED_TEST_TASK_DATABASE_URL (PostgreSQL, MySQL or TiDB)"]
async fn concurrent_releases_only_accept_each_current_lease_once() {
    use super::service_support::Host;
    use futures_util::future::join_all;
    use std::sync::Arc;

    let fixture = row_lock_fixture().await;
    let store = store(&fixture, 4).await;
    let host = Host::new(Arc::new(store.clone()), 1).await;
    host.service.shutdown().await.unwrap();
    let leases = leases(&store, 18).await;
    let counts = || {
        let metrics = host.service.render_metrics();
        let read = |name| {
            metrics
                .lines()
                .find_map(|line| {
                    line.strip_prefix(name)?
                        .strip_prefix(' ')?
                        .parse::<u64>()
                        .ok()
                })
                .unwrap_or_default()
        };
        (
            read("kxed_task_group_commit_batch_total"),
            read("kxed_task_group_commit_write_total"),
        )
    };
    let before = counts();
    let results = join_all(leases.iter().enumerate().flat_map(|(index, &lease)| {
        let mut stale = lease;
        match index % 3 {
            0 => stale.owner[0] ^= 1,
            1 => stale.incarnation[0] ^= 1,
            _ => stale.generation += 1,
        }
        [
            store.release(stale),
            store.release(lease),
            store.release(lease),
        ]
    }))
    .await;
    assert_eq!(results.len(), leases.len() * 3);
    for group in results.as_chunks::<3>().0 {
        assert_eq!(group[0], Ok(false));
        assert_ne!(group[1].as_ref().unwrap(), group[2].as_ref().unwrap());
    }
    if fixture.database.get_database_backend() == DbBackend::MySql {
        let after = counts();
        let writes = after.1 - before.1;
        assert_eq!(writes, results.len() as u64);
        assert!((1..writes).contains(&(after.0 - before.0)));
    }
    let next = store.claim(claim(2)).await.unwrap();
    assert_eq!(next.len(), leases.len());
    for task in next {
        let current = task.lease.unwrap();
        let old = leases.iter().find(|lease| lease.id == current.id).unwrap();
        assert!(!store.release(*old).await.unwrap());
        assert!(store.release(current).await.unwrap());
    }
    store.close().await.unwrap();
}

fn spawn_checkpoint(
    store: &SqlTaskStore,
    lease: TaskLease,
) -> JoinHandle<Result<bool, TaskStoreError>> {
    let store = store.clone();
    enqueued(async move { store.checkpoint(lease, checkpoint()).await })
}

fn spawn_finish(
    store: &SqlTaskStore,
    lease: TaskLease,
) -> JoinHandle<Result<bool, TaskStoreError>> {
    let store = store.clone();
    enqueued(async move {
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
    let held = RowLock::hold(&fixture, leases[0].id).await;
    let stalled = spawn_checkpoint(&store, leases[0]);
    held.until_waiters(1).await;
    let stale = TaskLease {
        generation: leases[1].generation + 1,
        ..leases[1]
    };
    let stale = spawn_finish(&store, stale);
    let finished = spawn_finish(&store, leases[1]);
    let admitted = {
        let store = store.clone();
        enqueued(async move { store.admit(admission()).await })
    };
    held.release().await;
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
    let gate = RowLock::hold(&fixture, leases[0].id).await;
    let stalled = spawn_checkpoint(&store, leases[0]);
    gate.until_waiters(1).await;
    // 第二把锁挡住下一批里的检查点，直到它超过 5s 的锁等待上限。
    let timeout = RowLock::hold(&fixture, leases[1].id).await;
    let blocked = spawn_checkpoint(&store, leases[1]);
    let neighbours = [
        spawn_finish(&store, leases[2]),
        spawn_finish(&store, leases[3]),
    ];
    gate.release().await;
    assert_eq!(stalled.await.unwrap(), Ok(true));
    // 第二把锁一直持有：同批的结算只有在批次因锁等待超时回滚、逐项重做之后才可能完成。
    for neighbour in neighbours {
        assert_eq!(neighbour.await.unwrap(), Ok(true));
    }
    timeout.release().await;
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
    let held = RowLock::hold(&fixture, leases[0].id).await;
    let stalled = spawn_checkpoint(&store, leases[0]);
    held.until_waiters(1).await;
    let task = admission();
    let admitted = store
        .admit_by(task.clone(), Instant::now() + ADMIT_DEADLINE)
        .await;
    held.release().await;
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
    let held = RowLock::hold(&fixture, first).await;
    let blocked = {
        let store = store.clone();
        tokio::spawn(async move {
            store
                .cancel(first, Bytes::new(), RETENTION, Actor::system())
                .await
        })
    };
    held.until_waiters(1).await;
    let other = store.cancel(second, Bytes::new(), RETENTION, Actor::system());
    let other = tokio::time::timeout(kxed_core::testing::EVENT_LIMIT, other)
        .await
        .expect("a cancel on another row must not queue behind the blocked one");
    assert_eq!(other, Ok(Some(TaskStatus::Cancelled)));
    assert!(!blocked.is_finished());
    held.release().await;
    assert_eq!(blocked.await.unwrap(), Ok(Some(TaskStatus::Cancelled)));
    store.close().await.unwrap();
}
