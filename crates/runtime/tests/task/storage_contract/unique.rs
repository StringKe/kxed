use super::{RETENTION, Store, admission, child, child_claim, claim, definition};
use crate::service_support::until_async;
use kxed_runtime::task::storage::{TaskAdmission, UniqueKey, UniquePolicy, cancelled_result};
use kxed_runtime::task::{TaskMode, TaskStatus};
use std::time::Duration;

fn unique(key: u8, policy: UniquePolicy) -> TaskAdmission {
    termed(key, policy, None, false)
}

/// 窗口与 `Replace` 都挂在提交的这一条上：`replace` 的值是被取消那条结果的保留期。
pub fn termed(
    key: u8,
    policy: UniquePolicy,
    period: Option<Duration>,
    replace: bool,
) -> TaskAdmission {
    TaskAdmission {
        unique: Some(UniqueKey {
            digest: [key; 32],
            policy,
            period,
            replace: replace.then_some(RETENTION),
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
    for (key, policy, period) in [
        (4, UniquePolicy::UntilFinished, None),
        (5, UniquePolicy::UntilStarted, None),
        (
            6,
            UniquePolicy::UntilFinished,
            Some(Duration::from_secs(3600)),
        ),
        (
            7,
            UniquePolicy::UntilStarted,
            Some(Duration::from_secs(3600)),
        ),
    ] {
        let attempts: Vec<_> = (0..4).map(|_| termed(key, policy, period, false)).collect();
        let admitted = tokio::join!(
            store.admit(attempts[0].clone()),
            other.admit(attempts[1].clone()),
            store.admit(attempts[2].clone()),
            other.admit(attempts[3].clone()),
        );
        let ids = [admitted.0, admitted.1, admitted.2, admitted.3]
            .map(|result| result.unwrap_or_else(|error| panic!("key {key}: {error:?}")));
        assert!(attempts.iter().any(|attempt| attempt.id == ids[0]));
        assert!(ids.iter().all(|id| *id == ids[0]), "{ids:?}");
        let mut stored = 0;
        for attempt in &attempts {
            stored += usize::from(store.get(attempt.id).await.unwrap().is_some());
        }
        assert_eq!(stored, 1);
    }
}

/// 唯一键窗口随持有者记录按存储时钟判定：窗口到期后放行同键新提交入队且原持有者状态不变；同连接上 1h 窗口的独立持有者继续拦截同键提交。
pub async fn a_unique_window_ends_on_the_store_clock(store: Store, other: Store) {
    let until_finished = UniquePolicy::UntilFinished;
    let brief = termed(10, until_finished, Some(Duration::from_millis(1)), false);
    let long = termed(11, until_finished, Some(Duration::from_secs(3600)), false);
    assert_eq!(store.admit(brief.clone()).await.unwrap(), brief.id);
    assert_eq!(store.admit(long.clone()).await.unwrap(), long.id);
    let successor = termed(10, until_finished, Some(Duration::from_secs(3600)), false);
    until_async(async || other.admit(successor.clone()).await.unwrap() == successor.id).await;
    let held = store.get(brief.id).await.unwrap().unwrap();
    assert_eq!(held.status, TaskStatus::Queued);
    let later = termed(11, until_finished, None, false);
    assert_eq!(other.admit(later).await.unwrap(), long.id);
    let after = termed(10, until_finished, None, false);
    assert_eq!(other.admit(after).await.unwrap(), successor.id);
}

/// `Replace` 取消处于 `Queued` 或 `Scheduled` 的未开始持有者并写入取消结果，新提交入队接管唯一键，后续 `Keep` 提交返回该替代者 id，领取仅领出新记录。
pub async fn replace_cancels_a_pending_holder_and_takes_the_key(store: Store, other: Store) {
    let until_finished = UniquePolicy::UntilFinished;
    let mut replacements = Vec::new();
    for (key, scheduled) in [(12, false), (13, true)] {
        let mut first = unique(key, until_finished);
        first.scheduled = scheduled;
        first.due_unix_ms = if scheduled { i64::MAX / 2 } else { 0 };
        assert_eq!(store.admit(first.clone()).await.unwrap(), first.id);
        let replacement = termed(key, until_finished, None, true);
        assert_eq!(
            other.admit(replacement.clone()).await.unwrap(),
            replacement.id
        );
        let prior = store.get(first.id).await.unwrap().unwrap();
        assert_eq!(prior.status, TaskStatus::Cancelled);
        let cancelled = cancelled_result(&replacement.task_type).unwrap();
        assert_eq!(prior.result.as_deref(), Some(cancelled.as_ref()));
        let duplicate = unique(key, until_finished);
        assert_eq!(store.admit(duplicate).await.unwrap(), replacement.id);
        replacements.push(replacement.id);
    }
    let mut claimed: Vec<_> = store
        .claim(claim(1))
        .await
        .unwrap()
        .iter()
        .map(|task| task.admission.id)
        .collect();
    claimed.sort();
    replacements.sort();
    assert_eq!(claimed, replacements);
}

/// 执行中的持有者不可替换：`UntilFinished` 下同键提交返回该持有者 id；`UntilStarted` 下持有者进入执行后已释放唯一键，新提交独立入队而原持有者继续执行。
pub async fn replace_never_touches_a_running_holder(store: Store, other: Store) {
    let finished = unique(14, UniquePolicy::UntilFinished);
    let started = unique(15, UniquePolicy::UntilStarted);
    store.admit(finished.clone()).await.unwrap();
    store.admit(started.clone()).await.unwrap();
    assert_eq!(store.claim(claim(1)).await.unwrap().len(), 2);
    let blocked = termed(14, UniquePolicy::UntilFinished, None, true);
    assert_eq!(other.admit(blocked.clone()).await.unwrap(), finished.id);
    assert!(other.get(blocked.id).await.unwrap().is_none());
    let freed = termed(15, UniquePolicy::UntilStarted, None, true);
    assert_eq!(other.admit(freed.clone()).await.unwrap(), freed.id);
    for id in [finished.id, started.id] {
        let held = store.get(id).await.unwrap().unwrap();
        assert_eq!(held.status, TaskStatus::Running);
    }
}

/// 释放回队列、已写入 child 的图 root 被 `Replace` 时，root 与它的 child 一起关闭：child 带 child 声明的取消结果，之后领不到任何 child。
pub async fn replace_closes_the_children_of_a_released_graph_root(store: Store, other: Store) {
    let until_finished = UniquePolicy::UntilFinished;
    let holder = unique(17, until_finished);
    store.admit(holder.clone()).await.unwrap();
    let lease = store.claim(claim(1)).await.unwrap().pop().unwrap();
    let lease = lease.lease.unwrap();
    store
        .open_graph(lease, definition(TaskMode::MapReduce))
        .await
        .unwrap()
        .unwrap();
    let request = child(lease, 0);
    store.append_graph_child(request.clone()).await.unwrap();
    assert!(store.release(lease).await.unwrap());
    let replacement = termed(17, until_finished, None, true);
    let admitted = other.admit(replacement.clone()).await.unwrap();
    assert_eq!(admitted, replacement.id);
    let old = store.get(holder.id).await.unwrap().unwrap();
    assert_eq!(old.status, TaskStatus::Cancelled);
    let closed = store.get(request.task.id).await.unwrap().unwrap();
    assert_eq!(closed.status, TaskStatus::Cancelled);
    assert_eq!(closed.result.as_deref(), Some(&b"child-cancelled"[..]));
    assert!(other.claim(child_claim(2)).await.unwrap().is_empty());
    let claimed = other.claim(claim(3)).await.unwrap();
    assert_eq!(claimed.len(), 1);
    assert_eq!(claimed[0].admission.id, replacement.id);
}

/// 两条连接并发替换同一个键：每一次都入队自己，随后一条条取消前一位，最后同键只剩一条未结束的记录。
pub async fn concurrent_replacements_leave_one_pending_record(store: Store, other: Store) {
    let until_finished = UniquePolicy::UntilFinished;
    let first = unique(16, until_finished);
    store.admit(first.clone()).await.unwrap();
    let attempts: Vec<_> = (0..3)
        .map(|_| termed(16, until_finished, None, true))
        .collect();
    let admitted = tokio::join!(
        store.admit(attempts[0].clone()),
        other.admit(attempts[1].clone()),
        store.admit(attempts[2].clone()),
    );
    for (admitted, attempt) in [admitted.0, admitted.1, admitted.2]
        .into_iter()
        .zip(&attempts)
    {
        assert_eq!(admitted.unwrap(), attempt.id);
    }
    let mut pending = 0;
    for id in std::iter::once(first.id).chain(attempts.iter().map(|attempt| attempt.id)) {
        let status = store.get(id).await.unwrap().unwrap().status;
        pending += usize::from(status == TaskStatus::Queued);
    }
    assert_eq!(pending, 1);
}
