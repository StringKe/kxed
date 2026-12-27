use super::{GROUP_LIMIT, GroupCommit, GroupMode, QUEUE_BYTES, QUEUE_ITEMS, WRITE_OVERHEAD, Write};
use crate::task::storage::sql::settlement::Finish;
use crate::task::storage::sql::{SqlTaskStore, SqlTaskStoreConfig};
use crate::task::storage::{
    MAX_STORED_TASK_BYTES, StoredTaskType, TaskAdmission, TaskLease, TaskStore, TaskStoreError,
};
use crate::task::{TaskId, TaskStatus};
use bytes::Bytes;
use kxed_core::audit::Actor;
use kxed_core::testing::EVENT_LIMIT;
use std::sync::Arc;
use std::time::Duration;
use tokio::task::JoinHandle;

pub(super) async fn store() -> (SqlTaskStore, Arc<GroupCommit>, tempfile::TempDir) {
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

pub(super) fn admission(bytes: usize) -> TaskAdmission {
    let input = Bytes::from(vec![7; bytes]);
    TaskAdmission {
        id: TaskId::from_bytes(*uuid::Uuid::new_v4().as_bytes()),
        task_type: StoredTaskType {
            kind: 100,
            name: "group_commit_test".into(),
            version: 1,
        },
        fingerprint: *blake3::hash(&input).as_bytes(),
        input,
        due_unix_ms: 0,
        scheduled: false,
        idempotency: None,
        actor: Actor::system(),
        priority: crate::task::TaskPriority::Normal,
        trace: None,
        exclusive: None,
        unique: None,
    }
}

pub(super) fn observe<T>(group: &GroupCommit, read: impl FnOnce(&super::State) -> T) -> T {
    read(&group.state.lock().unwrap())
}

pub(super) async fn until(mut done: impl FnMut() -> bool, what: &str) {
    tokio::time::timeout(EVENT_LIMIT, async {
        while !done() {
            tokio::time::sleep(Duration::from_millis(1)).await;
        }
    })
    .await
    .expect(what);
}

fn enqueued(group: &GroupCommit, id: TaskId) -> bool {
    observe(group, |state| {
        state
            .queue
            .iter()
            .any(|queued| matches!(&queued.write, Write::Admit(task, ..) if task.id == id))
    })
}

/// 写锁被占住时提交 `count` 条接纳，返回写锁释放前就已结束的（被拒绝的）条数，并确认其余全部提交。
async fn admit_while_stalled(count: usize, bytes: usize) -> usize {
    let (store, group, _directory) = store().await;
    let stalled = group.serial_writer().await.unwrap();
    let tasks = (0..count).map(|_| admission(bytes)).collect::<Vec<_>>();
    let admissions = tasks
        .into_iter()
        .map(|task| {
            let store = store.clone();
            tokio::spawn(async move { store.admit(task).await })
        })
        .collect::<Vec<JoinHandle<_>>>();
    // 写闸关着时入队的写入要么还在队列，要么被 drain 取走后停在写闸上；被拒的那些已经结束。
    until(
        || {
            let rejected = admissions
                .iter()
                .filter(|admission| admission.is_finished())
                .count();
            rejected + observe(&group, |state| state.queue.len() + state.dequeued) == count
        },
        "every admission was either queued or rejected",
    )
    .await;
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
    tokio::time::timeout(kxed_core::testing::EVENT_LIMIT, async {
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
    let stalled = group.serial_writer().await.unwrap();
    // 第一波填满后 drain 取走一批并停在写锁上，空出的位置由第二波补满，结算入队时接纳已占到上限。
    let mut admissions = flood(&store, QUEUE_ITEMS + GROUP_LIMIT).await;
    until(
        || observe(&group, |state| state.dequeued > 0),
        "drain took a batch",
    )
    .await;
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
    let queued = || {
        observe(&group, |state| {
            state
                .queue
                .iter()
                .any(|queued| matches!(&queued.write, Write::Finish(..)))
        })
    };
    until(
        || queued() || finish.is_finished(),
        "the settlement was decided",
    )
    .await;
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
    let stalled = group.serial_writer().await.unwrap();
    let task = admission(8);
    let id = task.id;
    let deadline = tokio::time::Instant::now() + Duration::from_millis(50);
    assert_eq!(
        store.admit_by(task, deadline).await,
        Err(TaskStoreError::Overloaded)
    );
    drop(stalled);
    let barrier = store.admit(admission(8)).await.unwrap();
    assert!(store.get(barrier).await.unwrap().is_some());
    assert!(store.get(id).await.unwrap().is_none());
    store.close().await.unwrap();
}

#[test]
fn server_batches_take_at_most_half_the_pool() {
    let lanes = |max| match GroupMode::server(max) {
        GroupMode::Server { lanes } => lanes,
        GroupMode::Serial => unreachable!(),
    };
    assert_eq!((lanes(1), lanes(2), lanes(4), lanes(9)), (1, 1, 2, 4));
}

#[tokio::test]
async fn server_batches_lock_rows_in_one_order() {
    let lease = |byte| TaskLease {
        id: TaskId::from_bytes([byte; 16]),
        ..stale_lease()
    };
    let finish = |byte| {
        let (reply, _) = tokio::sync::oneshot::channel();
        let statement = sea_orm::sea_query::Query::update().to_owned();
        let finish = Finish {
            statement,
            lease: lease(byte),
            status: TaskStatus::Succeeded,
            retention: Duration::from_secs(1),
            bytes: 0,
        };
        Write::Finish(Box::new(finish), reply)
    };
    let checkpoint = |byte| {
        let (reply, _) = tokio::sync::oneshot::channel();
        let checkpoint = crate::task::storage::TaskCheckpoint {
            input: Bytes::new(),
            due_unix_ms: 0,
            status: TaskStatus::Running,
            attempt: 1,
            sequence: 1,
        };
        Write::Checkpoint(lease(byte), checkpoint, reply)
    };
    let admit = |key: Option<u8>, byte| {
        let (reply, _) = tokio::sync::oneshot::channel();
        let mut task = admission(8);
        task.id = TaskId::from_bytes([byte; 16]);
        task.idempotency = key.map(|key| [key; 32]);
        let state = crate::task::storage::admit_gate::AdmitGate::new();
        let by = Actor::system()
            .stamp(kxed_core::audit::ActorIdKind::BigInt)
            .unwrap();
        Write::Admit(Box::new(task), by, reply, state, None)
    };
    let mut batch = [
        admit(Some(1), 1),
        finish(9),
        admit(None, 7),
        checkpoint(3),
        admit(None, 2),
    ];
    batch.sort_by_key(super::batch::lock_order);
    let order = batch
        .iter()
        .map(super::batch::lock_order)
        .collect::<Vec<_>>();
    let id = |byte| TaskId::from_bytes([byte; 16]);
    assert_eq!(
        order,
        [
            (false, None, id(3)),
            (false, None, id(9)),
            (true, None, id(2)),
            (true, None, id(7)),
            (true, Some([1; 32]), id(1))
        ]
    );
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

/// 调用方在等待写锁期间放弃的接纳在批次执行时跳过，同批其余等待中的接纳正常提交。
#[tokio::test]
async fn a_write_abandoned_before_its_batch_runs_is_never_committed() {
    let (store, group, _directory) = store().await;
    let stalled = group.serial_writer().await.unwrap();
    let abandoned = admission(8);
    let id = abandoned.id;
    assert!(
        tokio::time::timeout(Duration::from_millis(50), store.admit(abandoned))
            .await
            .is_err()
    );
    let task = admission(8);
    let queued = task.id;
    let waiting = {
        let store = store.clone();
        tokio::spawn(async move { store.admit(task).await })
    };
    until(
        || enqueued(&group, queued),
        "the second admission was queued",
    )
    .await;
    drop(stalled);
    let kept = waiting.await.unwrap().unwrap();
    assert!(store.get(kept).await.unwrap().is_some());
    assert!(store.get(id).await.unwrap().is_none());
    store.close().await.unwrap();
}

/// 多线程并发写入超过单批上限时，锁外排序分批与并发入队保持所有写入完成且队列计数归零。
#[tokio::test(flavor = "multi_thread", worker_threads = 4)]
async fn concurrent_admits_across_multiple_batches_drain_cleanly() {
    let (store, group, _directory) = store().await;
    let stalled = group.serial_writer().await.unwrap();
    let wave_one = GROUP_LIMIT * 2 + 19;
    let wave_two = GROUP_LIMIT + 13;

    let mut handles = Vec::with_capacity(wave_one + wave_two);
    for _ in 0..wave_one {
        let store = store.clone();
        handles.push(tokio::spawn(
            async move { store.admit(admission(16)).await },
        ));
    }
    until(
        || observe(&group, |state| state.queue.len() + state.dequeued) == wave_one,
        "first wave queued or waiting at write gate",
    )
    .await;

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
    until(
        || {
            observe(&group, |state| {
                state
                    .queue
                    .iter()
                    .any(|queued| matches!(&queued.write, Write::Finish(..)))
            })
        },
        "settlement queued ahead of remaining admits",
    )
    .await;

    drop(stalled);
    for _ in 0..wave_two {
        let store = store.clone();
        handles.push(tokio::spawn(
            async move { store.admit(admission(24)).await },
        ));
    }

    assert_eq!(finish.await.unwrap(), Ok(false));
    let mut ids = Vec::with_capacity(handles.len());
    for handle in handles {
        ids.push(handle.await.unwrap().unwrap());
    }
    for id in ids {
        assert!(store.get(id).await.unwrap().is_some());
    }
    observe(&group, |state| {
        assert!(state.queue.is_empty());
        assert_eq!(state.bytes, 0);
        assert_eq!(state.admit_items, 0);
        assert_eq!(state.admit_bytes, 0);
        assert_eq!(state.in_flight_take_items, 0);
    });
    store.close().await.unwrap();
}
