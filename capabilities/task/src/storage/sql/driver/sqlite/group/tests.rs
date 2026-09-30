use super::{GroupCommit, GROUP_LIMIT, QUEUE_BYTES, QUEUE_ITEMS, WRITE_OVERHEAD};
use crate::storage::sql::{SqlTaskStore, SqlTaskStoreConfig};
use crate::storage::{
    StoredTaskType, TaskAdmission, TaskStore, TaskStoreError, MAX_STORED_TASK_BYTES,
};
use crate::TaskId;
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
            Err(TaskStoreError::Unavailable)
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
