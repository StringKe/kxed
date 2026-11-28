use super::tests::{admission, observe, store, until};
use crate::task::storage::{TaskStore, TaskStoreError};
use kxed_core::testing::EVENT_LIMIT;

/// 写闸关着时先让 drain 取走一条写入停在写闸上，随后入队的单条接纳与 `admit_all` 会在下一个批次里一起提交。
#[tokio::test(flavor = "multi_thread")]
async fn a_failing_batch_admission_rolls_back_only_its_own_records() {
    let (store, group, _directory) = store().await;
    let mut holder = admission(8);
    holder.idempotency = Some([1; 32]);
    store.admit(holder).await.unwrap();

    let stalled = group.serial_writer().await.unwrap();
    let before = observe(&group, |state| state.dequeued);
    let first = tokio::spawn({
        let store = store.clone();
        async move { store.admit(admission(8)).await }
    });
    until(
        || observe(&group, |state| state.dequeued == before + 1),
        "the first write waits at the write gate",
    )
    .await;
    let (single, fresh, mut clash) = (admission(8), admission(8), admission(16));
    clash.idempotency = Some([1; 32]);
    let (single_id, fresh_id) = (single.id, fresh.id);
    let alone = tokio::spawn({
        let store = store.clone();
        async move { store.admit(single).await }
    });
    let deadline = tokio::time::Instant::now() + EVENT_LIMIT;
    let batch = tokio::spawn({
        let store = store.clone();
        async move { store.admit_all(vec![fresh, clash], deadline).await }
    });
    until(
        || observe(&group, |state| state.queue.len() == 2),
        "both admissions queue behind the first batch",
    )
    .await;
    drop(stalled);

    first.await.unwrap().unwrap();
    assert_eq!(alone.await.unwrap().unwrap(), single_id);
    assert!(matches!(
        batch.await.unwrap(),
        Err(TaskStoreError::IdempotencyConflict)
    ));
    assert!(store.get(single_id).await.unwrap().is_some());
    assert!(store.get(fresh_id).await.unwrap().is_none());
    store.close().await.unwrap();
}
