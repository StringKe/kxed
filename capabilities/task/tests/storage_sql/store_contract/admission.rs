use super::{admission, claim, Store};
use kxed_task::TaskStatus;

const SKEW_MILLIS: i64 = 600_000;

/// 以 due 相对存储时钟的偏移模拟两台机器的时钟差：接纳方本机时钟领先时，立即任务在唤醒的那次领取中就可领取。
pub async fn immediate_admission_is_claimable_under_a_lagging_store_clock(
    store: Store,
    other: Store,
) {
    let now = store.clock_unix_millis().await.unwrap();
    let mut scheduled = admission();
    scheduled.due_unix_millis = now + SKEW_MILLIS;
    scheduled.scheduled = true;
    store.admit(scheduled.clone()).await.unwrap();
    let mut immediate = admission();
    immediate.due_unix_millis = now + SKEW_MILLIS;
    store.admit(immediate.clone()).await.unwrap();
    let claimed = other.claim(claim(2)).await.unwrap();
    assert_eq!(claimed.len(), 1);
    assert_eq!(claimed[0].admission.id, immediate.id);
    let later = other.clock_unix_millis().await.unwrap();
    assert!(claimed[0].admission.due_unix_millis <= later);
    let kept = other.get(scheduled.id).await.unwrap().unwrap();
    assert_eq!(kept.status, TaskStatus::Scheduled);
    assert_eq!(kept.admission.due_unix_millis, now + SKEW_MILLIS);
}

/// 存储时钟领先时保留本机 due，执行端按本机时钟换算不会把立即任务当成未来任务。
pub async fn immediate_admission_keeps_its_due_under_a_leading_store_clock(
    store: Store,
    other: Store,
) {
    let now = store.clock_unix_millis().await.unwrap();
    let mut immediate = admission();
    immediate.due_unix_millis = now - SKEW_MILLIS;
    store.admit(immediate.clone()).await.unwrap();
    let stored = other.get(immediate.id).await.unwrap().unwrap();
    assert_eq!(stored.status, TaskStatus::Queued);
    assert_eq!(stored.admission.due_unix_millis, now - SKEW_MILLIS);
    let claimed = other.claim(claim(2)).await.unwrap();
    assert_eq!(claimed.len(), 1);
    assert_eq!(claimed[0].admission.due_unix_millis, now - SKEW_MILLIS);
}
