use super::{RETENTION, Store, admission, claim, declaration};
use crate::service_support::{UNTESTED_LEASE, until_async};
use kxed_runtime::task::storage::{
    ClaimLimit, StoredTask, StoredTaskType, TaskAdmission, TaskClaim, TaskRate,
};
use kxed_runtime::task::{TaskId, TaskStatus};
use std::time::Duration;

fn limited(owner: u8, rate: Option<TaskRate>, global_concurrency: Option<u32>) -> TaskClaim {
    TaskClaim {
        limits: vec![ClaimLimit {
            group: declaration().kind,
            declarations: vec![declaration()],
            rate,
            global_concurrency,
        }],
        ..claim(owner)
    }
}

async fn admit(store: &Store, count: usize) -> Vec<TaskId> {
    let mut ids = Vec::with_capacity(count);
    for _ in 0..count {
        let task = admission();
        ids.push(store.admit(task).await.unwrap());
    }
    ids
}

async fn finish(store: &Store, task: &StoredTask) {
    let lease = task.lease.unwrap();
    let finished = store.finish(lease, TaskStatus::Succeeded, "done".into(), RETENTION);
    assert!(finished.await.unwrap());
}

/// 全局并发 2：两条连接合计只领出 2 条，其余保持 `Queued` 且无租约；结束或交还一条后方可再领出一条。
pub async fn global_concurrency_caps_running_tasks_across_connections(store: Store, other: Store) {
    let ids = admit(&store, 5).await;
    let first = store.claim(limited(1, None, Some(2))).await.unwrap();
    assert_eq!(first.len(), 2);
    assert!(
        other
            .claim(limited(2, None, Some(2)))
            .await
            .unwrap()
            .is_empty()
    );
    for id in &ids {
        let record = other.get(*id).await.unwrap().unwrap();
        let running = first.iter().any(|task| task.admission.id == *id);
        assert_eq!(record.lease.is_some(), running);
        if !running {
            assert_eq!(record.status, TaskStatus::Queued);
        }
    }
    finish(&store, &first[0]).await;
    let second = other.claim(limited(2, None, Some(2))).await.unwrap();
    assert_eq!(second.len(), 1);
    assert!(
        store
            .claim(limited(1, None, Some(2)))
            .await
            .unwrap()
            .is_empty()
    );
    assert!(store.release(first[1].lease.unwrap()).await.unwrap());
    assert_eq!(
        other.claim(limited(2, None, Some(2))).await.unwrap().len(),
        1
    );
}

/// 全局并发 1，两条连接同时领取：每轮合计至多领出 1 条，未获名额的记录保持 `Queued` 且无租约；持有者结束后下一轮继续领取，直至全部记录各执行一次。
pub async fn concurrent_claims_never_exceed_the_global_concurrency(store: Store, other: Store) {
    const TASKS: usize = 6;
    let ids = admit(&store, TASKS).await;
    let mut finished = 0;
    for _ in 0..TASKS * 4 {
        if finished == TASKS {
            break;
        }
        let (left, right) = tokio::join!(
            store.claim(limited(1, None, Some(1))),
            other.claim(limited(2, None, Some(1))),
        );
        let (left, right) = (left.unwrap(), right.unwrap());
        let running: Vec<(&Store, &StoredTask)> = left
            .iter()
            .map(|task| (&store, task))
            .chain(right.iter().map(|task| (&other, task)))
            .collect();
        assert!(running.len() <= 1, "{} Tasks hold one slot", running.len());
        for id in &ids {
            let record = other.get(*id).await.unwrap().unwrap();
            let holder = running.iter().any(|(_, task)| task.admission.id == *id);
            if !holder && record.status != TaskStatus::Succeeded {
                assert_eq!((record.status, record.lease), (TaskStatus::Queued, None));
            }
        }
        if let Some((owner, task)) = running.first() {
            finish(owner, task).await;
            finished += 1;
        }
    }
    assert_eq!(finished, TASKS, "every Task runs once the slot frees");
}

/// 名额随租约存续：持有者停止续租后按存储时钟到期让出，另一条连接随后可领取。
pub async fn a_global_slot_follows_the_lease_of_its_holder(store: Store, other: Store) {
    admit(&store, 2).await;
    let held = store.claim(limited(1, None, Some(1))).await.unwrap();
    assert_eq!(held.len(), 1);
    let lease = held[0].lease.unwrap();
    assert!(store.renew(lease, UNTESTED_LEASE).await.unwrap());
    assert!(
        other
            .claim(limited(2, None, Some(1)))
            .await
            .unwrap()
            .is_empty()
    );
    assert!(store.renew(lease, Duration::from_millis(1)).await.unwrap());
    until_async(async || {
        !other
            .claim(limited(2, None, Some(1)))
            .await
            .unwrap()
            .is_empty()
    })
    .await;
}

/// 每小时 2 条：两条连接合计只领出 2 条，结束它们也不放行第三条；没有声明限额的领取不受影响。
pub async fn a_rate_window_caps_starts_across_connections(store: Store, other: Store) {
    let hourly = Some(TaskRate::new(2, UNTESTED_LEASE));
    admit(&store, 4).await;
    let first = store.claim(limited(1, hourly, None)).await.unwrap();
    assert_eq!(first.len(), 2);
    for task in &first {
        finish(&store, task).await;
    }
    assert!(
        other
            .claim(limited(2, hourly, None))
            .await
            .unwrap()
            .is_empty()
    );
    assert_eq!(other.claim(claim(2)).await.unwrap().len(), 2);
}

/// 带限额的声明没有到期记录时领取为空且不占名额；到期后与同一次领取里不带限额的声明一起领出。
pub async fn a_limited_claim_without_due_work_takes_no_slot(store: Store, other: Store) {
    let hourly = Some(TaskRate::new(1, UNTESTED_LEASE));
    let free = StoredTaskType {
        kind: 430,
        name: "store_contract_unlimited".into(),
        version: 1,
    };
    let both = |owner| TaskClaim {
        declarations: vec![declaration(), free.clone()],
        ..limited(owner, hourly, None)
    };
    assert!(store.claim(both(1)).await.unwrap().is_empty());
    let now = store.clock().await.unwrap();
    let later = TaskAdmission {
        due_unix_ms: now + 3_600_000,
        scheduled: true,
        ..admission()
    };
    store.admit(later).await.unwrap();
    assert!(other.claim(both(2)).await.unwrap().is_empty());
    let unlimited = TaskAdmission {
        task_type: free.clone(),
        ..admission()
    };
    store.admit(unlimited.clone()).await.unwrap();
    let due = admit(&store, 1).await[0];
    let mut claimed: Vec<TaskId> = other
        .claim(both(2))
        .await
        .unwrap()
        .iter()
        .map(|task| task.admission.id)
        .collect();
    claimed.sort_by_key(ToString::to_string);
    let mut expected = vec![unlimited.id, due];
    expected.sort_by_key(ToString::to_string);
    assert_eq!(claimed, expected);
}

/// 1ms 窗口每窗 1 条：同一次领取只领出 1 条；窗口按存储时钟推进后，另一条连接领到下一条，记录从未被交还计数。
pub async fn a_rate_window_moves_on_with_the_store_clock(store: Store, other: Store) {
    let rate = Some(TaskRate::new(1, Duration::from_millis(1)));
    let ids = admit(&store, 2).await;
    let first = store.claim(limited(1, rate, None)).await.unwrap();
    assert_eq!(first.len(), 1);
    let waiting = ids.iter().find(|id| **id != first[0].admission.id).unwrap();
    let record = other.get(*waiting).await.unwrap().unwrap();
    assert_eq!((record.status, record.lease), (TaskStatus::Queued, None));
    until_async(async || {
        let next = other.claim(limited(2, rate, None)).await.unwrap();
        next.iter().any(|task| task.admission.id == *waiting)
    })
    .await;
}
