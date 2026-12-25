use super::{RETENTION, Store, admission, child, child_claim, root};
use kxed_runtime::task::storage::{BatchProgress, StoredTask};
use kxed_runtime::task::{TaskMode, TaskStatus};

async fn settle(store: &Store, task: &StoredTask, status: TaskStatus) {
    let lease = task.lease.unwrap();
    assert!(
        store
            .finish(lease, status, "child".into(), RETENTION)
            .await
            .unwrap()
    );
}

/// 批次进度按 root id 读取、不要租约，两条连接读到同一份：emit 与 seal 改总数，child 结算后分别计入成功、失败与取消。
pub async fn batch_progress_counts_children_by_outcome(store: Store, other: Store) {
    let root = root(&*store, TaskMode::Map).await;
    let empty = other.batch_progress(root.id).await.unwrap();
    assert_eq!(empty, Some(BatchProgress::default()));
    for ordinal in 0..3 {
        store
            .append_graph_child(child(root, ordinal))
            .await
            .unwrap();
    }
    assert!(store.seal_graph(root, 3).await.unwrap());
    let running = other.claim(child_claim(2)).await.unwrap();
    assert_eq!(running.len(), 2);
    settle(&other, &running[0], TaskStatus::Succeeded).await;
    settle(&other, &running[1], TaskStatus::Failed).await;
    let progress = store.batch_progress(root.id).await.unwrap().unwrap();
    let expected = BatchProgress {
        total: 3,
        sealed: true,
        succeeded: 1,
        failed: 1,
        cancelled: 0,
    };
    assert_eq!(progress, expected);
    assert_eq!((progress.pending(), progress.is_finished()), (1, false));
    let last = store.claim(child_claim(1)).await.unwrap();
    settle(&store, &last[0], TaskStatus::Cancelled).await;
    let done = other.batch_progress(root.id).await.unwrap().unwrap();
    assert_eq!(done.cancelled, 1);
    assert!(done.is_finished() && done.percent() == 100);
    let plain = admission();
    store.admit(plain.clone()).await.unwrap();
    assert_eq!(other.batch_progress(plain.id).await.unwrap(), None);
    assert_eq!(other.batch_progress(admission().id).await.unwrap(), None);
}
