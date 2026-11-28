use super::{admission, claim, Store, RETENTION};
use kxed_runtime::task::storage::{Inspection, TaskAdmission, TaskLease};
use kxed_runtime::task::{TaskId, TaskStatus};

fn followers(count: usize) -> Vec<TaskAdmission> {
    (0..count).map(|_| admission()).collect()
}

fn sorted(ids: impl IntoIterator<Item = TaskId>) -> Vec<TaskId> {
    let mut ids: Vec<TaskId> = ids.into_iter().collect();
    ids.sort();
    ids
}

async fn leased(store: &Store, parent: &TaskAdmission) -> TaskLease {
    store.admit(parent.clone()).await.unwrap();
    let claimed = store.claim(claim(1)).await.unwrap();
    assert_eq!(
        sorted(claimed.iter().map(|task| task.admission.id)),
        [parent.id]
    );
    claimed[0].lease.unwrap()
}

/// 赢得结算时后继与终态一起写入：另一条连接读到终态的同时就能领到全部后继，后继按立即任务入队。
pub async fn followers_are_admitted_with_the_winning_settlement(store: Store, other: Store) {
    let parent = admission();
    let lease = leased(&store, &parent).await;
    let next = followers(2);
    let settled = store.finish_with(
        lease,
        TaskStatus::Succeeded,
        "done".into(),
        RETENTION,
        next.clone(),
    );
    assert!(settled.await.unwrap());
    let stored = other.get(parent.id).await.unwrap().unwrap();
    assert_eq!(stored.status, TaskStatus::Succeeded);
    let claimed = other.claim(claim(2)).await.unwrap();
    assert_eq!(
        sorted(claimed.iter().map(|task| task.admission.id)),
        sorted(next.iter().map(|task| task.id))
    );
}

/// 租约已失效的结算不写终态，也不写任何后继：两者同成同败，父记录照常由下一个 owner 领取。
pub async fn a_lost_settlement_admits_no_followers(store: Store, other: Store) {
    let parent = admission();
    let lease = leased(&store, &parent).await;
    assert!(store.release(lease).await.unwrap());
    let next = followers(1);
    let settled = store.finish_with(
        lease,
        TaskStatus::Failed,
        "failed".into(),
        RETENTION,
        next.clone(),
    );
    assert!(!settled.await.unwrap());
    assert!(matches!(
        other.inspect(next[0].id).await.unwrap(),
        Inspection::Absent
    ));
    let claimed = other.claim(claim(2)).await.unwrap();
    assert_eq!(
        sorted(claimed.iter().map(|task| task.admission.id)),
        [parent.id]
    );
}
