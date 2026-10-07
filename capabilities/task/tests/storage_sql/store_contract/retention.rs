use super::{admission, claim, Store};
use kxed_task::storage::{Inspection, TaskAdmission};
use kxed_task::{TaskId, TaskStatus};
use std::time::Duration;

const RETENTION: Duration = Duration::from_millis(50);
const GRACE: Duration = Duration::from_secs(60);
const SETTLE: Duration = Duration::from_secs(30);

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

/// 刚结束的记录跨过保留期边界时只读成 `Found` 或 `Expired`，不读成 `Absent`。两个连接并发读，
/// 读请求分散到池里不同连接：检查分成多条语句时，各连接时钟不一致会把仍在的记录读成不存在。
pub async fn a_record_crossing_its_retention_never_reads_as_absent(store: Store, other: Store) {
    let task = admission();
    store.admit(task.clone()).await.unwrap();
    let lease = store.claim(claim(1)).await.unwrap()[0].lease.unwrap();
    let finish = store.finish(lease, TaskStatus::Succeeded, "done".into(), RETENTION);
    assert!(finish.await.unwrap());
    let id = task.id;
    let readers = [store, other].into_iter().cycle().take(8).map(|reader| async move {
        let mut found = 0_u32;
        loop {
            match reader.inspect(id).await.unwrap() {
                Inspection::Found(_) => found += 1,
                Inspection::Expired { .. } => return found,
                Inspection::Absent => panic!("a settled record crossing its retention reads as absent after {found} visible reads"),
            }
        }
    });
    tokio::time::timeout(SETTLE, futures_util::future::join_all(readers))
        .await
        .expect("the record never reads as expired");
}

/// 过期记录的幂等键可以重用；重用只把键改指新记录，旧记录在宽限期内仍读成 `Expired`，回收旧记录也不解除新记录的键。
pub async fn a_reused_idempotency_key_keeps_the_expired_record_until_the_grace_ends(
    store: Store,
    other: Store,
) {
    let mut task = admission();
    task.idempotency = Some(*blake3::hash(task.id.to_string().as_bytes()).as_bytes());
    store.admit(task.clone()).await.unwrap();
    let lease = store.claim(claim(1)).await.unwrap()[0].lease.unwrap();
    let finish = store.finish(lease, TaskStatus::Succeeded, "done".into(), RETENTION);
    assert!(finish.await.unwrap());
    tokio::time::sleep(RETENTION * 4).await;
    let keyed = || TaskAdmission {
        idempotency: task.idempotency,
        ..admission()
    };
    let replacement = keyed();
    assert_eq!(
        store.admit(replacement.clone()).await.unwrap(),
        replacement.id
    );
    assert!(matches!(
        other.inspect(task.id).await.unwrap(),
        Inspection::Expired { .. }
    ));
    assert!(matches!(
        other.inspect(replacement.id).await.unwrap(),
        Inspection::Found(_)
    ));
    assert_eq!(store.prune(64, GRACE).await.unwrap(), 0);
    while store.prune(64, Duration::ZERO).await.unwrap() != 0 {}
    assert!(matches!(
        other.inspect(task.id).await.unwrap(),
        Inspection::Absent
    ));
    assert_eq!(other.admit(keyed()).await.unwrap(), replacement.id);
}
