//! `TaskStore::cancel_pending`：只取消 Scheduled 与 Queued 的记录，执行中的 root 与图 child 保持不动；超过一页时返回剩余标志，Queued 的图 root 连同其 child 一起关闭。

use super::{admission, child, definition, root, Store, RETENTION};
use bytes::Bytes;
use kxed_core::audit::Actor;
use kxed_runtime::task::storage::{StoredTaskType, TaskAdmission};
use kxed_runtime::task::{TaskId, TaskMode, TaskStatus};

const CANCELLED: &[u8] = b"cancelled";

fn targets() -> Vec<(StoredTaskType, Bytes)> {
    let result = Bytes::from_static(CANCELLED);
    vec![
        (super::declaration(), result.clone()),
        (definition(TaskMode::Map).child_type, result),
    ]
}

async fn status(store: &Store, id: TaskId) -> TaskStatus {
    store.get(id).await.unwrap().unwrap().status
}

pub async fn cancel_pending_leaves_running_roots_and_graph_children_alone(
    store: Store,
    other: Store,
) {
    let running = root(&*store, TaskMode::Map).await;
    let request = child(running, 0);
    store.append_graph_child(request.clone()).await.unwrap();
    let now = store.clock_unix_ms().await.unwrap();
    let scheduled = TaskAdmission {
        scheduled: true,
        due_unix_ms: now + 3_600_000,
        ..admission()
    };
    let queued = admission();
    let elsewhere = TaskAdmission {
        task_type: StoredTaskType {
            kind: 409,
            name: "store_contract_elsewhere".into(),
            version: 1,
        },
        ..admission()
    };
    for record in [&scheduled, &queued, &elsewhere] {
        store.admit(record.clone()).await.unwrap();
    }
    let (mut cancelled, more) = other
        .cancel_pending(targets(), 64, RETENTION, Actor::system())
        .await
        .unwrap();
    cancelled.sort();
    let mut expected = vec![scheduled.id, queued.id];
    expected.sort();
    assert_eq!((cancelled, more), (expected, false));
    for id in [scheduled.id, queued.id] {
        let record = other.get(id).await.unwrap().unwrap();
        assert_eq!(record.status, TaskStatus::Cancelled);
        assert_eq!(record.result.as_deref(), Some(CANCELLED));
    }
    assert_eq!(status(&other, request.task.id).await, TaskStatus::Queued);
    assert_eq!(status(&other, elsewhere.id).await, TaskStatus::Queued);
    assert!(!status(&other, running.id).await.is_terminal());
    assert!(store.renew(running, RETENTION).await.unwrap());
}

pub async fn cancel_pending_pages_and_closes_a_queued_graph_root(store: Store, other: Store) {
    let released = root(&*store, TaskMode::Map).await;
    let request = child(released, 0);
    store.append_graph_child(request.clone()).await.unwrap();
    assert!(store.release(released).await.unwrap());
    let queued = [admission(), admission()];
    for record in &queued {
        store.admit(record.clone()).await.unwrap();
    }
    let cancel = || other.cancel_pending(targets(), 2, RETENTION, Actor::system());
    let (first, more) = cancel().await.unwrap();
    assert_eq!((first.len(), more), (2, true));
    let (second, more) = cancel().await.unwrap();
    assert_eq!((second.len(), more), (1, false));
    let mut cancelled: Vec<TaskId> = first.into_iter().chain(second).collect();
    cancelled.sort();
    let mut expected = vec![released.id, queued[0].id, queued[1].id];
    expected.sort();
    assert_eq!(cancelled, expected);
    assert_eq!(status(&other, request.task.id).await, TaskStatus::Cancelled);
    let (none, more) = cancel().await.unwrap();
    assert!(none.is_empty() && !more);
}
