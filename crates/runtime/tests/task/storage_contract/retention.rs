use super::{admission, claim, Store};
use crate::service_support::{until_async, STORAGE_SETTLE};
use kxed_runtime::task::storage::{Inspection, TaskAdmission};
use kxed_runtime::task::{TaskId, TaskStatus};
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::{Arc, Mutex};
use std::time::Duration;

/// 并发可见性用例的保留期，远长于用例时长，读者看到的任何不可见都不是保留期到了。
const HELD: Duration = Duration::from_secs(600);
/// 保留期按存储时钟到期，取最短值后轮询可观测结果。
const RETENTION: Duration = Duration::from_millis(1);
/// 跨越边界的用例在保留期内就开始并发读，保留期留出跨越前的读窗口。
const CROSSING: Duration = Duration::from_millis(50);
const GRACE: Duration = Duration::from_secs(60);

async fn until_expired(reader: &Store, id: TaskId) {
    until_async(async || !matches!(reader.inspect(id).await.unwrap(), Inspection::Found(_))).await;
}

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
    let settled = store.clock_unix_ms().await.unwrap();
    until_expired(&other, task.id).await;
    let expired = |inspection| match inspection {
        Inspection::Expired { expired_at_unix_ms } => expired_at_unix_ms,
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

/// 刚结束的记录跨过保留期边界时只读为 `Found` 或 `Expired`，不读为 `Absent`。
/// 两个连接并发读取使请求分散到连接池内不同连接：若检查拆为多条语句，连接间时钟差异会把在期记录误判为不存在。
pub async fn a_record_crossing_its_retention_never_reads_as_absent(store: Store, other: Store) {
    let task = admission();
    store.admit(task.clone()).await.unwrap();
    let lease = store.claim(claim(1)).await.unwrap()[0].lease.unwrap();
    let finish = store.finish(lease, TaskStatus::Succeeded, "done".into(), CROSSING);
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
    tokio::time::timeout(STORAGE_SETTLE, futures_util::future::join_all(readers))
        .await
        .expect("the record never reads as expired");
}

/// 已被写者确认接纳的记录，在保留期内被两个连接上的并发读者紧循环读取，`inspect` 与 `get` 都不能读成不存在或过期。
/// 读语句与写事务落在池里不同连接、连接换代时，仍在的记录不能因某条连接的快照或时钟而不可见。
pub async fn a_visible_record_never_reads_as_absent_under_concurrent_readers(
    store: Store,
    other: Store,
) {
    const RECORDS: usize = 48;
    const READERS: usize = 4;
    let seen = Arc::new(Mutex::new(Vec::<TaskId>::new()));
    let done = Arc::new(AtomicBool::new(false));
    let readers = (0..READERS).map(|index| {
        let reader = if index % 2 == 0 { &store } else { &other };
        let (reader, seen, done) = (reader.clone(), seen.clone(), done.clone());
        tokio::spawn(async move {
            let mut visible = 0_u64;
            loop {
                let finished = done.load(Ordering::Acquire);
                let ids = seen.lock().unwrap().clone();
                for id in ids {
                    match reader.inspect(id).await.unwrap() {
                        Inspection::Found(_) => visible += 1,
                        Inspection::Expired { .. } => panic!("{id} inspected as expired within its retention after {visible} visible reads"),
                        Inspection::Absent => panic!("{id} inspected as absent within its retention after {visible} visible reads"),
                    }
                    assert!(reader.get(id).await.unwrap().is_some(), "{id} read as none by get within its retention");
                }
                if finished {
                    return visible;
                }
                tokio::task::yield_now().await;
            }
        })
    });
    let readers: Vec<_> = readers.collect();
    for _ in 0..RECORDS {
        let task = admission();
        store.admit(task.clone()).await.unwrap();
        seen.lock().unwrap().push(task.id);
        let lease = store.claim(claim(1)).await.unwrap()[0].lease.unwrap();
        let finish = store.finish(lease, TaskStatus::Succeeded, "done".into(), HELD);
        assert!(finish.await.unwrap());
    }
    done.store(true, Ordering::Release);
    for reader in readers {
        assert!(reader.await.unwrap() > 0);
    }
}

/// 过期记录的幂等键允许重用；重用将键指向新记录，先前的记录在宽限期内仍读为 `Expired`，回收先前的记录不解除新记录的键绑定。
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
    until_expired(&other, task.id).await;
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
