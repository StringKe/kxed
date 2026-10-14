use super::{admission, claim, Store, RETENTION};
use kxed_task::storage::{TaskAdmission, UniqueKey, UniquePolicy};
use kxed_task::TaskStatus;

fn unique(key: u8, policy: UniquePolicy) -> TaskAdmission {
    TaskAdmission {
        unique: Some(UniqueKey {
            digest: [key; 32],
            policy,
        }),
        ..admission()
    }
}

/// 同键记录结束前，两条连接上的重复接纳都返回第一条的 id 且不写入；执行中照样挡住，结束后同键接纳一条新的。不同键互不影响。
pub async fn a_unique_key_admits_one_unfinished_task(store: Store, other: Store) {
    let until_finished = UniquePolicy::UntilFinished;
    let first = unique(1, until_finished);
    let duplicate = unique(1, until_finished);
    let unrelated = unique(2, until_finished);
    assert_eq!(store.admit(first.clone()).await.unwrap(), first.id);
    assert_eq!(other.admit(duplicate.clone()).await.unwrap(), first.id);
    assert!(other.get(duplicate.id).await.unwrap().is_none());
    assert_eq!(other.admit(unrelated.clone()).await.unwrap(), unrelated.id);
    let claimed = store.claim(claim(1)).await.unwrap();
    let held = claimed
        .iter()
        .find(|task| task.admission.id == first.id)
        .unwrap();
    let running = unique(1, until_finished);
    assert_eq!(other.admit(running.clone()).await.unwrap(), first.id);
    let lease = held.lease.unwrap();
    let done = store.finish(lease, TaskStatus::Succeeded, "done".into(), RETENTION);
    assert!(done.await.unwrap());
    let next = unique(1, until_finished);
    assert_eq!(other.admit(next.clone()).await.unwrap(), next.id);
    assert_eq!(
        store.admit(unique(1, until_finished)).await.unwrap(),
        next.id
    );
}

/// `UntilStarted` 只挡到持有者开始执行：领取之后同键接纳新的一条，新的一条在队列里时再挡住后来者。
pub async fn an_until_started_key_frees_once_the_holder_runs(store: Store, other: Store) {
    let until_started = UniquePolicy::UntilStarted;
    let first = unique(3, until_started);
    assert_eq!(store.admit(first.clone()).await.unwrap(), first.id);
    assert_eq!(
        other.admit(unique(3, until_started)).await.unwrap(),
        first.id
    );
    let claimed = store.claim(claim(1)).await.unwrap();
    assert_eq!(claimed.len(), 1);
    let second = unique(3, until_started);
    assert_eq!(other.admit(second.clone()).await.unwrap(), second.id);
    assert_eq!(
        store.admit(unique(3, until_started)).await.unwrap(),
        second.id
    );
}

/// 两条连接并发提交同键的四条，全部返回同一个 id，存储里只有那一条。
pub async fn concurrent_duplicates_converge_on_one_record(store: Store, other: Store) {
    let attempts: Vec<_> = (0..4)
        .map(|_| unique(4, UniquePolicy::UntilFinished))
        .collect();
    let admitted = tokio::join!(
        store.admit(attempts[0].clone()),
        other.admit(attempts[1].clone()),
        store.admit(attempts[2].clone()),
        other.admit(attempts[3].clone()),
    );
    let ids = [admitted.0, admitted.1, admitted.2, admitted.3].map(Result::unwrap);
    assert!(ids.iter().all(|id| *id == ids[0]), "{ids:?}");
    let mut stored = 0;
    for attempt in &attempts {
        stored += usize::from(store.get(attempt.id).await.unwrap().is_some());
    }
    assert_eq!(stored, 1);
}
