use super::{admission, claim, Store};
use crate::service_support::until_async;
use kxed_runtime::task::storage::Inspection;
use kxed_runtime::task::TaskStatus;
use std::time::Duration;

const AHEAD_MS: i64 = 3_600_000;
const SHORT_RETENTION: Duration = Duration::from_millis(1);

async fn scheduled_due(store: &Store) -> u64 {
    let census = store.status_census().await.unwrap();
    let row = census
        .iter()
        .find(|row| row.status == TaskStatus::Scheduled);
    row.map_or(0, |row| row.due)
}

/// 到期偏移只搬移 `due` 的比较：偏移前未到期的记录偏移后可领取、被计入到期数；偏移后租约仍按存储时钟，别的领取者领不到在租的记录，保留期也照存储时钟到期。
/// 偏移是 `TestClock` 前移时 testing 装饰层交给存储的，生产恒为 0。
pub async fn a_due_skew_moves_only_the_due_comparison(store: Store, other: Store) {
    let now = store.clock().await.unwrap();
    let mut task = admission();
    task.scheduled = true;
    task.due_unix_ms = now + AHEAD_MS / 2;
    store.admit(task.clone()).await.unwrap();
    assert_eq!(scheduled_due(&store).await, 0);
    assert!(store.claim(claim(1)).await.unwrap().is_empty());

    store.set_due_skew_ms(AHEAD_MS);
    other.set_due_skew_ms(-AHEAD_MS);
    assert_eq!(scheduled_due(&store).await, 1);
    assert_eq!(scheduled_due(&other).await, 0);
    let claimed = store.claim(claim(1)).await.unwrap();
    assert_eq!(claimed.len(), 1);
    assert_eq!(claimed[0].admission.id, task.id);
    store.set_due_skew_ms(0);
    other.set_due_skew_ms(AHEAD_MS);
    assert!(
        other.claim(claim(2)).await.unwrap().is_empty(),
        "a skewed due comparison must not free a live lease"
    );

    let lease = claimed[0].lease.unwrap();
    let finish = store.finish(lease, TaskStatus::Succeeded, "done".into(), SHORT_RETENTION);
    assert!(finish.await.unwrap());
    other.set_due_skew_ms(-AHEAD_MS);
    until_async(async || {
        matches!(
            other.inspect(task.id).await.unwrap(),
            Inspection::Expired { .. }
        )
    })
    .await;
}
