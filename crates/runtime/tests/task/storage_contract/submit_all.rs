//! `TaskStore::admit_all`（`submit_all` 的存储入口）：整批一次写入并按输入同序返回 id；任一条冲突时整批回滚，另一连接读不到任何一条。
//! 批内各条记录的唯一键窗口与 `Replace` 按批内顺序在同一次写入中生效。

use super::unique::termed;
use super::{Store, admission, claim};
use crate::service_support::until_async;
use bytes::Bytes;
use kxed_core::testing::UNTESTED_DEADLINE;
use kxed_runtime::task::TaskStatus;
use kxed_runtime::task::storage::{TaskAdmission, TaskStoreError, UniquePolicy, cancelled_result};
use std::time::Duration;

fn deadline() -> tokio::time::Instant {
    tokio::time::Instant::now() + UNTESTED_DEADLINE
}

fn with(input: &'static [u8]) -> TaskAdmission {
    carrying(admission(), input)
}

/// 换掉一条接纳的输入，指纹随之重算：同一个用例里的输入互不相同，误读参数段时读到的字节不会与取消结果相同。
fn carrying(mut task: TaskAdmission, input: &'static [u8]) -> TaskAdmission {
    task.fingerprint = *blake3::hash(input).as_bytes();
    task.input = Bytes::from_static(input);
    task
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
    assert!(
        store
            .admit_all(Vec::new(), deadline())
            .await
            .unwrap()
            .is_empty()
    );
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

/// 带幂等键的记录在批里各自按键收敛：用同样的键与输入重发整批，每条返回第一次接纳的 id，重发的新 id 不留记录，批里新增的无键记录照常写入。
pub async fn submit_all_converges_keyed_records_on_their_first_admission(
    store: Store,
    other: Store,
) {
    let keyed = |input: &'static [u8]| {
        let mut task = with(input);
        task.idempotency = Some(*blake3::hash(task.id.to_string().as_bytes()).as_bytes());
        task
    };
    let (first, second) = (keyed(b"first"), keyed(b"second"));
    let admitted = store
        .admit_all(vec![first.clone(), second.clone()], deadline())
        .await
        .unwrap();
    assert_eq!(admitted, vec![first.id, second.id]);
    let resend = |task: &TaskAdmission| TaskAdmission {
        id: with(b"unused").id,
        ..task.clone()
    };
    let (again, also) = (resend(&first), resend(&second));
    let fresh = with(b"fresh");
    let ids = other
        .admit_all(vec![again.clone(), fresh.clone(), also.clone()], deadline())
        .await
        .unwrap();
    assert_eq!(ids, vec![first.id, fresh.id, second.id]);
    for id in [again.id, also.id] {
        assert!(other.get(id).await.unwrap().is_none(), "{id} was kept");
    }
    assert!(store.get(fresh.id).await.unwrap().is_some());
}

/// 键已用于别的输入时整批以 `IdempotencyConflict` 失败，批里排在它前后的无键记录都不留下。
pub async fn submit_all_leaves_nothing_when_a_key_was_used_for_other_input(
    store: Store,
    other: Store,
) {
    let mut held = with(b"held");
    held.idempotency = Some(*blake3::hash(held.id.to_string().as_bytes()).as_bytes());
    store.admit(held.clone()).await.unwrap();
    let other_input = TaskAdmission {
        idempotency: held.idempotency,
        ..with(b"other input")
    };
    let (before, after) = (with(b"before"), with(b"after"));
    let batch = vec![before.clone(), other_input, after.clone()];
    let failed = other.admit_all(batch, deadline()).await;
    assert!(
        matches!(failed, Err(TaskStoreError::IdempotencyConflict)),
        "{failed:?}"
    );
    for id in [before.id, after.id] {
        assert!(
            store.get(id).await.unwrap().is_none(),
            "{id} was left behind"
        );
    }
}

/// 批内各条记录的唯一键窗口按存储时钟独立生效：1ms 窗口到期后放行同键新提交且原记录保持 `Queued`，1h 窗口在有效期内继续拦截同键提交。
pub async fn submit_all_stores_the_unique_window_of_each_record(store: Store, other: Store) {
    let until_finished = UniquePolicy::UntilFinished;
    let brief = termed(20, until_finished, Some(Duration::from_millis(1)), false);
    let long = termed(21, until_finished, Some(Duration::from_secs(3600)), false);
    let ids = store
        .admit_all(vec![brief.clone(), long.clone()], deadline())
        .await
        .unwrap();
    assert_eq!(ids, vec![brief.id, long.id]);
    let successor = termed(20, until_finished, Some(Duration::from_secs(3600)), false);
    until_async(async || other.admit(successor.clone()).await.unwrap() == successor.id).await;
    assert_eq!(
        store.get(brief.id).await.unwrap().unwrap().status,
        TaskStatus::Queued
    );
    let blocked = termed(21, until_finished, None, false);
    assert_eq!(other.admit(blocked.clone()).await.unwrap(), long.id);
    assert!(other.get(blocked.id).await.unwrap().is_none());
}

/// 批内的 `Replace` 按输入顺序取消批外处于 `Queued` 或 `Scheduled` 的同键持有者，同批后续同键 `Keep` 记录返回该替代者 id。
/// 被取消记录不可领取且结果逐字节等于 `cancelled_result`，同时核对输入以防参数段错位。
pub async fn submit_all_replaces_pending_holders_in_batch_order(store: Store, other: Store) {
    let until_finished = UniquePolicy::UntilFinished;
    let queued = carrying(termed(22, until_finished, None, false), b"replaced-queued");
    let mut scheduled = carrying(
        termed(23, until_finished, None, false),
        b"replaced-scheduled",
    );
    scheduled.scheduled = true;
    scheduled.due_unix_ms = i64::MAX / 2;
    store
        .admit_all(vec![queued.clone(), scheduled.clone()], deadline())
        .await
        .unwrap();
    let replaces_queued = carrying(
        termed(22, until_finished, None, true),
        b"replacement-queued",
    );
    let replaces_scheduled = carrying(
        termed(23, until_finished, None, true),
        b"replacement-scheduled",
    );
    let keep = carrying(termed(22, until_finished, None, false), b"kept");
    let ids = other
        .admit_all(
            vec![
                replaces_queued.clone(),
                replaces_scheduled.clone(),
                keep.clone(),
            ],
            deadline(),
        )
        .await
        .unwrap();
    assert_eq!(
        ids,
        vec![
            replaces_queued.id,
            replaces_scheduled.id,
            replaces_queued.id
        ]
    );
    let cancelled = cancelled_result(&replaces_queued.task_type).unwrap();
    for old in [&queued, &scheduled] {
        let record = store.get(old.id).await.unwrap().unwrap();
        assert_eq!(record.status, TaskStatus::Cancelled);
        assert_eq!(record.result.as_deref(), Some(cancelled.as_ref()));
        assert_eq!(record.admission.input, old.input);
    }
    assert!(store.get(keep.id).await.unwrap().is_none());
    let mut claimed: Vec<_> = store
        .claim(claim(1))
        .await
        .unwrap()
        .into_iter()
        .map(|task| (task.admission.id, task.admission.input))
        .collect();
    claimed.sort_by_key(|(id, _)| *id);
    let mut replacements = vec![
        (replaces_queued.id, replaces_queued.input.clone()),
        (replaces_scheduled.id, replaces_scheduled.input.clone()),
    ];
    replacements.sort_by_key(|(id, _)| *id);
    assert_eq!(claimed, replacements);
}
