//! `TaskStore::admit_all`（`submit_all` 的存储入口）：整批一次写入、与输入同序返回 id；任一条冲突时整批不写，另一个连接读不到其中任何一条。

use super::{admission, Store};
use bytes::Bytes;
use kxed_core::testing::UNTESTED_DEADLINE;
use kxed_task::storage::{TaskAdmission, TaskStoreError};
use kxed_task::TaskStatus;

fn deadline() -> tokio::time::Instant {
    tokio::time::Instant::now() + UNTESTED_DEADLINE
}

fn with(input: &'static [u8]) -> TaskAdmission {
    TaskAdmission {
        input: Bytes::from_static(input),
        fingerprint: *blake3::hash(input).as_bytes(),
        ..admission()
    }
}

pub async fn submit_all_admits_every_record_in_one_write(store: Store, other: Store) {
    let batch = vec![with(b"first"), with(b"second"), with(b"third")];
    let ids = store.admit_all(batch.clone(), deadline()).await.unwrap();
    let expected: Vec<_> = batch.iter().map(|record| record.id).collect();
    assert_eq!(ids, expected);
    for record in &batch {
        let stored = other.get(record.id).await.unwrap().unwrap();
        assert_eq!(stored.status, TaskStatus::Queued);
        assert_eq!(stored.admission.input, record.input);
    }
    assert!(store
        .admit_all(Vec::new(), deadline())
        .await
        .unwrap()
        .is_empty());
}

/// 中间一条与已有记录同 id 而接纳不同：整批以 `IdempotencyConflict` 失败，它前后的两条都不留下。
pub async fn submit_all_leaves_nothing_when_one_record_conflicts(store: Store, other: Store) {
    let existing = with(b"existing");
    store.admit(existing.clone()).await.unwrap();
    let conflicting = TaskAdmission {
        id: existing.id,
        ..with(b"conflicting")
    };
    let (before, after) = (with(b"before"), with(b"after"));
    let batch = vec![before.clone(), conflicting, after.clone()];
    let failed = store.admit_all(batch, deadline()).await;
    assert!(
        matches!(failed, Err(TaskStoreError::IdempotencyConflict)),
        "{failed:?}"
    );
    for id in [before.id, after.id] {
        assert!(
            other.get(id).await.unwrap().is_none(),
            "{id} was left behind"
        );
    }
    let kept = other.get(existing.id).await.unwrap().unwrap();
    assert_eq!(kept.admission.input, existing.input);
}
