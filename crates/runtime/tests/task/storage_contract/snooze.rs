use super::{admission, claim, Store};
use bytes::Bytes;
use kxed_runtime::task::storage::{
    Exclusive, ExclusivePolicy, TaskAdmission, TaskCheckpoint, UniqueKey, UniquePolicy,
};
use kxed_runtime::task::TaskStatus;
use std::time::{Duration, SystemTime, UNIX_EPOCH};

fn keyed() -> TaskAdmission {
    TaskAdmission {
        unique: Some(UniqueKey {
            digest: [9; 32],
            policy: UniquePolicy::UntilFinished,
            period: None,
            replace: None,
        }),
        exclusive: Some(Exclusive::new("snooze:9", ExclusivePolicy::Queue).unwrap()),
        ..admission()
    }
}

fn later() -> i64 {
    let due = SystemTime::now() + Duration::from_secs(3600);
    i64::try_from(due.duration_since(UNIX_EPOCH).unwrap().as_millis()).unwrap()
}

/// `TaskCtx::snooze_for` 写回同一 attempt、未开始、`Scheduled` 并推后 due 后交还租约：记录在 due 前不可领取，互斥键随记录读回，唯一键经同键重复接纳返回原记录验证保持有效。
pub async fn a_snoozed_record_waits_for_its_due_and_keeps_its_keys(store: Store, other: Store) {
    let task = keyed();
    store.admit(task.clone()).await.unwrap();
    let lease = store.claim(claim(1)).await.unwrap()[0].lease.unwrap();
    let begin = TaskCheckpoint {
        input: Bytes::from_static(b"attempt-0-started"),
        due_unix_ms: 0,
        status: TaskStatus::Running,
        attempt: 0,
        sequence: 1,
    };
    assert!(store.checkpoint(lease, begin).await.unwrap());
    let snoozed = TaskCheckpoint {
        input: Bytes::from_static(b"attempt-0-snoozed"),
        due_unix_ms: later(),
        status: TaskStatus::Scheduled,
        attempt: 0,
        sequence: 2,
    };
    assert!(store.checkpoint(lease, snoozed.clone()).await.unwrap());
    assert!(store.release(lease).await.unwrap());
    let saved = other.get(task.id).await.unwrap().unwrap();
    assert_eq!(saved.status, TaskStatus::Scheduled);
    assert_eq!(saved.lease, None);
    assert_eq!(saved.admission.input, snoozed.input);
    assert_eq!(saved.admission.due_unix_ms, snoozed.due_unix_ms);
    assert_eq!(saved.admission.exclusive, task.exclusive);
    assert!(other.claim(claim(2)).await.unwrap().is_empty());
    let duplicate = keyed();
    assert_eq!(other.admit(duplicate.clone()).await.unwrap(), task.id);
    assert!(other.get(duplicate.id).await.unwrap().is_none());
}
