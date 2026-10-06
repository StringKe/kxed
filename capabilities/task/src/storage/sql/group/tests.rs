use super::{GroupCommit, GROUP_LIMIT, QUEUE_BYTES, QUEUE_ITEMS, WRITE_OVERHEAD};
use crate::storage::sql::{SqlTaskStore, SqlTaskStoreConfig};
use crate::storage::{
    StoredTaskType, TaskAdmission, TaskLease, TaskStore, TaskStoreError, MAX_STORED_TASK_BYTES,
};
use crate::{TaskId, TaskStatus};
use bytes::Bytes;
use kxed_core::audit::Actor;
use std::sync::Arc;
use std::time::Duration;
use tokio::task::JoinHandle;

async fn store() -> (SqlTaskStore, Arc<GroupCommit>, tempfile::TempDir) {
    let directory = tempfile::tempdir().unwrap();
    let config = SqlTaskStoreConfig {
        url: format!(
            "sqlite://{}?mode=rwc",
            directory.path().join("tasks.sqlite").display()
        )
        .into(),
        ..SqlTaskStoreConfig::default()
    };
    let store = SqlTaskStore::connect(&config).await.unwrap();
    let group = store.driver.group().unwrap().clone();
    (store, group, directory)
}

fn admission(bytes: usize) -> TaskAdmission {
    let input = Bytes::from(vec![7; bytes]);
    TaskAdmission {
        id: TaskId::from_bytes(*uuid::Uuid::new_v4().as_bytes()),
        task_type: StoredTaskType {
            kind: 100,
            identity: "group_commit_test".into(),
            version: 1,
        },
        fingerprint: *blake3::hash(&input).as_bytes(),
        input,
        due_unix_millis: 0,
        scheduled: false,
        idempotency: None,
        actor: Actor::system(),
        priority: crate::TaskPriority::Normal,
    }
}

/// 写锁被占住时提交 `count` 条接纳，返回写锁释放前就已结束的（被拒绝的）条数，并确认其余全部提交。
async fn admit_while_stalled(count: usize, bytes: usize) -> usize {
    let (store, group, _directory) = store().await;
    let stalled = group.writer().await;
    // 先构造再 spawn：拒绝发生在入队的同步段，首次 poll 不能被构造信封的耗时拖过下面的观察点。
    let tasks = (0..count).map(|_| admission(bytes)).collect::<Vec<_>>();
    let admissions = tasks
        .into_iter()
        .map(|task| {
            let store = store.clone();
            tokio::spawn(async move { store.admit(task).await })
        })
        .collect::<Vec<JoinHandle<_>>>();
    tokio::time::sleep(Duration::from_millis(200)).await;
    let (rejected, waiting): (Vec<_>, Vec<_>) =
        admissions.into_iter().partition(JoinHandle::is_finished);
    for admission in rejected {
        assert!(matches!(
            admission.await.unwrap(),
            Err(TaskStoreError::Overloaded)
        ));
    }
    let rejected = count - waiting.len();
    drop(stalled);
    for admission in waiting {
        let id = admission.await.unwrap().unwrap();
        assert!(store.get(id).await.unwrap().is_some());
    }
    store.close().await.unwrap();
    rejected
}

fn stale_lease() -> TaskLease {
    TaskLease {
        id: TaskId::from_bytes(*uuid::Uuid::new_v4().as_bytes()),
        incarnation: [1; 16],
        owner: [2; 16],
        generation: 1,
    }
}

/// 提交 `count` 条接纳，等到其中有被拒的，即接纳已占到它能占的上限。
async fn flood(
    store: &SqlTaskStore,
    count: usize,
) -> Vec<JoinHandle<Result<TaskId, TaskStoreError>>> {
    let tasks = (0..count).map(|_| admission(8)).collect::<Vec<_>>();
    let admissions = tasks
        .into_iter()
        .map(|task| {
            let store = store.clone();
            tokio::spawn(async move { store.admit(task).await })
        })
        .collect::<Vec<JoinHandle<_>>>();
    tokio::time::timeout(Duration::from_secs(10), async {
        while !admissions.iter().any(JoinHandle::is_finished) {
            tokio::time::sleep(Duration::from_millis(5)).await;
        }
    })
    .await
    .expect("the admit flood reaches its queue cap");
    admissions
}

/// 接纳洪泛只能占队列的一部分，结算写入仍能入队并在写锁释放后完成。
#[tokio::test]
async fn an_admit_flood_leaves_queue_room_for_settlement() {
    let (store, group, _directory) = store().await;
    let stalled = group.writer().await;
    // 第一波填满后 drain 取走一批并停在写锁上，空出的位置由第二波补满，结算入队时接纳已占到上限。
    let mut admissions = flood(&store, QUEUE_ITEMS + GROUP_LIMIT).await;
    tokio::time::sleep(Duration::from_millis(50)).await;
    admissions.extend(flood(&store, 2 * GROUP_LIMIT).await);
    let finish = {
        let store = store.clone();
        tokio::spawn(async move {
            store
                .finish(
                    stale_lease(),
                    TaskStatus::Succeeded,
                    Bytes::new(),
                    Duration::from_secs(60),
                )
                .await
        })
    };
    tokio::time::sleep(Duration::from_millis(100)).await;
    assert!(!finish.is_finished());
    drop(stalled);
    assert_eq!(finish.await.unwrap(), Ok(false));
    for admission in admissions {
        let _ = admission.await.unwrap();
    }
    store.close().await.unwrap();
}

/// 排队写入在开始执行前到期，返回确定未写入的 `Overloaded`，之后也不会被写入。
#[tokio::test]
async fn an_admit_that_expires_in_the_queue_is_definitely_not_written() {
    let (store, group, _directory) = store().await;
    let stalled = group.writer().await;
    let task = admission(8);
    let id = task.id;
    let deadline = tokio::time::Instant::now() + Duration::from_millis(50);
    assert_eq!(
        store.admit_within(task, deadline).await,
        Err(TaskStoreError::Overloaded)
    );
    drop(stalled);
    let barrier = store.admit(admission(8)).await.unwrap();
    assert!(store.get(barrier).await.unwrap().is_some());
    assert!(store.get(id).await.unwrap().is_none());
    store.close().await.unwrap();
}

#[tokio::test]
async fn a_stalled_writer_bounds_the_queued_write_count() {
    let rejected = admit_while_stalled(QUEUE_ITEMS + GROUP_LIMIT + 32, 8).await;
    assert!(rejected >= 32, "only {rejected} writes were rejected");
}

#[tokio::test]
async fn a_stalled_writer_bounds_the_queued_write_bytes() {
    let fitting = QUEUE_BYTES / (MAX_STORED_TASK_BYTES + WRITE_OVERHEAD);
    assert!(fitting + GROUP_LIMIT + 16 < QUEUE_ITEMS);
    let rejected = admit_while_stalled(fitting + GROUP_LIMIT + 16, MAX_STORED_TASK_BYTES).await;
    assert!(rejected >= 16, "only {rejected} writes were rejected");
}

/// 调用方在写锁等待期间放弃的接纳不再写入；同批仍在等待的写入照常提交。
#[tokio::test]
async fn a_write_abandoned_before_its_batch_runs_is_never_committed() {
    let (store, group, _directory) = store().await;
    let stalled = group.writer().await;
    let abandoned = admission(8);
    let id = abandoned.id;
    assert!(
        tokio::time::timeout(Duration::from_millis(50), store.admit(abandoned))
            .await
            .is_err()
    );
    let waiting = {
        let store = store.clone();
        tokio::spawn(async move { store.admit(admission(8)).await })
    };
    tokio::time::sleep(Duration::from_millis(50)).await;
    drop(stalled);
    let kept = waiting.await.unwrap().unwrap();
    assert!(store.get(kept).await.unwrap().is_some());
    assert!(store.get(id).await.unwrap().is_none());
    store.close().await.unwrap();
}
