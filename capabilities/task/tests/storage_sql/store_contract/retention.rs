use super::{admission, claim, Store};
use kxed_task::storage::Inspection;
use kxed_task::{TaskId, TaskStatus};
use std::time::Duration;

const RETENTION: Duration = Duration::from_millis(50);
const GRACE: Duration = Duration::from_secs(60);

/// 过了保留期的终态记录读成 `Expired`，宽限期内的回收不删除它；宽限期为零的回收删除后才读成 `Absent`。
pub async fn an_expired_record_stays_distinguishable_from_absent_until_the_grace_ends(
    store: Store,
    other: Store,
) {
    let task = admission();
    store.admit(task.clone()).await.unwrap();
    let lease = store.claim(claim(1)).await.unwrap()[0].lease.unwrap();
    let finish = store.finish(lease, TaskStatus::Succeeded, "done".into(), RETENTION);
    assert!(finish.await.unwrap());
    let settled = store.clock_unix_millis().await.unwrap();
    tokio::time::sleep(RETENTION * 4).await;
    let expired = |inspection| match inspection {
        Inspection::Expired {
            expired_at_unix_millis,
        } => expired_at_unix_millis,
        Inspection::Found(_) => panic!("record past its retention is still visible"),
        Inspection::Absent => panic!("record past its retention reads as absent"),
    };
    let expired_at = expired(other.inspect(task.id).await.unwrap());
    assert!(expired_at > 0 && expired_at <= settled + RETENTION.as_millis() as i64);
    assert!(other.get(task.id).await.unwrap().is_none());
    assert_eq!(store.prune(64, GRACE).await.unwrap(), 0);
    expired(other.inspect(task.id).await.unwrap());
    while store.prune(64, Duration::ZERO).await.unwrap() != 0 {}
    assert!(matches!(
        other.inspect(task.id).await.unwrap(),
        Inspection::Absent
    ));
    let unknown = TaskId::from_bytes(*uuid::Uuid::new_v4().as_bytes());
    assert!(matches!(
        other.inspect(unknown).await.unwrap(),
        Inspection::Absent
    ));
}
