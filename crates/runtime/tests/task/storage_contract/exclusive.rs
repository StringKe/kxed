use super::{admission, claim, Store, RETENTION};
use crate::service_support::{until_async, UNTESTED_LEASE};
use kxed_runtime::task::storage::{
    ClaimedTasks, Exclusive, ExclusivePolicy, StoredTask, TaskAdmission,
};
use kxed_runtime::task::{TaskId, TaskStatus};
use std::time::Duration;

fn keyed(key: &str, mode: ExclusivePolicy) -> TaskAdmission {
    TaskAdmission {
        exclusive: Some(Exclusive::new(key, mode).unwrap()),
        ..admission()
    }
}

async fn admit(store: &Store, tasks: &[&TaskAdmission]) {
    for task in tasks {
        store.admit((*task).clone()).await.unwrap();
    }
}

async fn claimed(store: &Store, owner: u8) -> ClaimedTasks {
    store.claim_rounds(claim(owner)).await.unwrap()
}

fn ids(tasks: &[StoredTask]) -> Vec<TaskId> {
    tasks.iter().map(|task| task.admission.id).collect()
}

async fn finish(store: &Store, task: &StoredTask, status: TaskStatus) {
    let lease = task.lease.unwrap();
    let finished = store.finish(lease, status, "done".into(), RETENTION);
    assert!(finished.await.unwrap());
}

/// 同键的两条记录同一时刻仅有一条持有租约，无键记录不受影响；持有者结束后另一条方可领取，另一条连接读到同一结论且占用不写入控制行。
pub async fn one_exclusive_key_is_held_by_one_task_at_a_time(store: Store, other: Store) {
    let queue = ExclusivePolicy::Queue;
    let (first, second) = (keyed("account:1", queue), keyed("account:1", queue));
    let free = admission();
    admit(&store, &[&first, &second, &free]).await;
    let stored = other.get(second.id).await.unwrap().unwrap();
    assert_eq!(stored.admission.exclusive, second.exclusive);
    let batch = claimed(&store, 1).await;
    assert!(batch.skipped.is_empty());
    assert!(ids(&batch.tasks).contains(&free.id));
    let holders: Vec<&StoredTask> = batch
        .tasks
        .iter()
        .filter(|task| task.admission.exclusive.is_some())
        .collect();
    assert_eq!(holders.len(), 1);
    assert_eq!(holders[0].admission.exclusive, first.exclusive);
    let waiting = if holders[0].admission.id == first.id {
        second.id
    } else {
        first.id
    };
    assert!(claimed(&other, 2).await.tasks.is_empty());
    assert!(other.control_rows().await.unwrap().is_empty());
    finish(&store, holders[0], TaskStatus::Succeeded).await;
    assert_eq!(ids(&claimed(&other, 2).await.tasks), [waiting]);
}

/// 交还租约同时让出互斥键：同键的记录随后由任一连接领取，仍然只有一条。
pub async fn releasing_the_holder_frees_its_exclusive_key(store: Store, other: Store) {
    let queue = ExclusivePolicy::Queue;
    let (first, second) = (keyed("account:2", queue), keyed("account:2", queue));
    admit(&store, &[&first, &second]).await;
    let held = claimed(&store, 1).await.tasks;
    assert_eq!(held.len(), 1);
    assert!(store.release(held[0].lease.unwrap()).await.unwrap());
    assert_eq!(claimed(&other, 2).await.tasks.len(), 1);
    assert!(claimed(&store, 3).await.tasks.is_empty());
}

/// `Skip` 的记录在同键被占用时照样领出，但放在 `skipped` 里由调用方结算，它的结算不动持有者的占用；键空闲时它照常执行。
pub async fn a_skip_task_is_handed_back_while_its_key_is_held(store: Store, other: Store) {
    let holder = keyed("report:daily", ExclusivePolicy::Queue);
    admit(&store, &[&holder]).await;
    let held = claimed(&store, 1).await.tasks;
    assert_eq!(ids(&held), [holder.id]);
    let latecomer = keyed("report:daily", ExclusivePolicy::Skip);
    admit(&store, &[&latecomer]).await;
    let batch = claimed(&other, 2).await;
    assert!(batch.tasks.is_empty());
    assert_eq!(ids(&batch.skipped), [latecomer.id]);
    finish(&other, &batch.skipped[0], TaskStatus::Cancelled).await;
    let queued = keyed("report:daily", ExclusivePolicy::Queue);
    admit(&store, &[&queued]).await;
    assert!(claimed(&other, 2).await.tasks.is_empty());
    finish(&store, &held[0], TaskStatus::Succeeded).await;
    let next = claimed(&other, 2).await.tasks;
    assert_eq!(ids(&next), [queued.id]);
    finish(&other, &next[0], TaskStatus::Succeeded).await;
    let alone = keyed("report:daily", ExclusivePolicy::Skip);
    admit(&store, &[&alone]).await;
    let batch = claimed(&store, 3).await;
    assert_eq!(ids(&batch.tasks), [alone.id]);
    assert!(batch.skipped.is_empty());
}

/// 占用随持有者租约存续：续租时同步延长，停止续租后按存储时钟到期让出，同键记录每次仅领出一条。
pub async fn an_exclusive_key_follows_the_lease_of_its_holder(store: Store, other: Store) {
    let queue = ExclusivePolicy::Queue;
    let (first, second) = (keyed("account:3", queue), keyed("account:3", queue));
    admit(&store, &[&first, &second]).await;
    let held = claimed(&store, 1).await.tasks;
    assert_eq!(held.len(), 1);
    let lease = held[0].lease.unwrap();
    assert!(store.renew(lease, UNTESTED_LEASE).await.unwrap());
    assert!(claimed(&other, 2).await.tasks.is_empty());
    assert!(store.renew(lease, Duration::from_millis(1)).await.unwrap());
    until_async(async || claimed(&other, 2).await.tasks.len() == 1).await;
    assert!(claimed(&store, 3).await.tasks.is_empty());
}
