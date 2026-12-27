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

#[tokio::test]
async fn select_batch_preserves_priority_fifo_order_and_accounting() {
    use super::{Queued, Write};
    use crate::task::storage::admit_gate::AdmitGate;
    use crate::task::storage::sql::settlement::Finish;
    use crate::task::storage::{TaskCheckpoint, TaskLease};
    use crate::task::{TaskId, TaskStatus};
    use bytes::Bytes;
    use kxed_core::audit::{Actor, ActorIdKind};
    use std::time::{Duration, Instant};

    let (mut store, _group, _directory) = store().await;
    let table_state = store.table_state.clone();
    let now = Instant::now();
    let stamp = Actor::system().stamp(ActorIdKind::BigInt).unwrap();

    let queued_admit = |byte: u8, len: usize| {
        let mut task = admission(len);
        task.id = TaskId::from_bytes([byte; 16]);
        let (reply, _) = tokio::sync::oneshot::channel();
        Queued {
            table_state: table_state.clone(),
            write: Write::Admit(Box::new(task), stamp.clone(), reply, AdmitGate::new(), None),
            at: now,
        }
    };
    let lease = |byte: u8| TaskLease {
        id: TaskId::from_bytes([byte; 16]),
        incarnation: [1; 16],
        owner: [2; 16],
        generation: 1,
    };
    let queued_checkpoint = |byte: u8| {
        let (reply, _) = tokio::sync::oneshot::channel();
        let checkpoint = TaskCheckpoint {
            input: Bytes::from_static(b"cp"),
            due_unix_ms: 0,
            status: TaskStatus::Running,
            attempt: 1,
            sequence: 1,
        };
        Queued {
            table_state: table_state.clone(),
            write: Write::Checkpoint(lease(byte), checkpoint, reply),
            at: now,
        }
    };
    let queued_finish = |byte: u8| {
        let (reply, _) = tokio::sync::oneshot::channel();
        let finish = Finish {
            statement: sea_orm::sea_query::Query::update().to_owned(),
            lease: lease(byte),
            status: TaskStatus::Succeeded,
            retention: Duration::from_secs(1),
            bytes: 10,
        };
        Queued {
            table_state: table_state.clone(),
            write: Write::Finish(Box::new(finish), reply),
            at: now,
        }
    };

    let pending = vec![
        queued_admit(1, 8),
        queued_checkpoint(2),
        queued_admit(3, 16),
        queued_finish(4),
        queued_admit(5, 32),
    ];
    let expected_weights: Vec<usize> = pending.iter().map(|q| q.write.weight()).collect();

    let selected = super::drain::select_batch(pending, 3, &mut store);
    assert_eq!(selected.batch.len(), 3);
    assert_eq!(selected.rest.len(), 2);

    // 优先级：Finish(4) -> Checkpoint(2) -> Admit(1)；剩余按入队顺序保留 Admit(3), Admit(5)。
    assert!(
        matches!(&selected.batch[0], Write::Finish(f, _) if f.lease.id == TaskId::from_bytes([4; 16]))
    );
    assert!(
        matches!(&selected.batch[1], Write::Checkpoint(l, _, _) if l.id == TaskId::from_bytes([2; 16]))
    );
    assert!(
        matches!(&selected.batch[2], Write::Admit(t, ..) if t.id == TaskId::from_bytes([1; 16]))
    );
    assert!(
        matches!(&selected.rest[0].write, Write::Admit(t, ..) if t.id == TaskId::from_bytes([3; 16]))
    );
    assert!(
        matches!(&selected.rest[1].write, Write::Admit(t, ..) if t.id == TaskId::from_bytes([5; 16]))
    );

    assert_eq!(
        selected.taken_bytes,
        expected_weights[3] + expected_weights[1] + expected_weights[0]
    );
    assert_eq!(selected.taken_admit_items, 1);
    assert_eq!(selected.taken_admit_bytes, expected_weights[0]);

    store.close().await.unwrap();
}
