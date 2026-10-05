use super::{admission, claim, declaration, Store};
use kxed_core::audit::Actor;
use kxed_task::storage::{DeadLetterScan, Inspection, StoredTaskType, TaskAdmission, TaskClaim};
use kxed_task::{TaskId, TaskStatus};
use std::time::Duration;

const KEPT: Duration = Duration::from_secs(3600);

fn other_type() -> StoredTaskType {
    StoredTaskType {
        kind: 410,
        identity: "store_contract_dead_other".into(),
        version: 1,
    }
}

/// 接纳、领取并以死信结算 `tasks`，返回按结算顺序的 id。
async fn bury(store: &Store, tasks: Vec<TaskAdmission>, retention: Duration) -> Vec<TaskId> {
    let mut ids = Vec::new();
    for task in tasks {
        let declarations = vec![task.task_type.clone()];
        store.admit(task.clone()).await.unwrap();
        let claimed = store
            .claim(TaskClaim {
                declarations,
                ..claim(1)
            })
            .await
            .unwrap();
        let lease = claimed
            .into_iter()
            .find(|record| record.admission.id == task.id)
            .unwrap()
            .lease
            .unwrap();
        let finish = store.finish(lease, TaskStatus::Dead, "dead".into(), retention);
        assert!(finish.await.unwrap());
        ids.push(task.id);
        // 死信时刻按毫秒记录，相邻两条错开一毫秒以上，翻页顺序才可预期。
        tokio::time::sleep(Duration::from_millis(3)).await;
    }
    ids
}

fn scan(identity: Option<&str>, limit: usize) -> DeadLetterScan {
    DeadLetterScan {
        identity: identity.map(str::to_owned),
        after: None,
        limit,
    }
}

/// 死信按进入时刻翻页，游标之后的页不重复不遗漏；按 identity 过滤只列出该声明的死信。
pub async fn dead_letters_page_by_death_time_and_filter_by_identity(store: Store, other: Store) {
    let mut tasks = vec![admission(), admission(), admission()];
    tasks[1].task_type = other_type();
    let ids = bury(&store, tasks, KEPT).await;
    let first = other.list_dead(scan(None, 2)).await.unwrap();
    assert_eq!(
        first.iter().map(|letter| letter.id).collect::<Vec<_>>(),
        ids[..2]
    );
    assert_eq!(first[1].task_type, other_type());
    let rest = other
        .list_dead(DeadLetterScan {
            after: Some(first[1].cursor()),
            ..scan(None, 2)
        })
        .await
        .unwrap();
    assert_eq!(
        rest.iter().map(|letter| letter.id).collect::<Vec<_>>(),
        ids[2..]
    );
    let filtered = other
        .list_dead(scan(Some(&declaration().identity), 64))
        .await
        .unwrap();
    assert_eq!(
        filtered.iter().map(|letter| letter.id).collect::<Vec<_>>(),
        [ids[0], ids[2]]
    );
    assert!(other
        .list_dead(scan(Some("store_contract_unknown"), 64))
        .await
        .unwrap()
        .is_empty());
    assert!(other.list_dead(scan(None, 0)).await.is_err());
}

/// 重投在一次原子写入里删除死信并接纳替代记录：旧 id 读成不存在，替代记录可领取并继承幂等键；
/// 同一死信的第二次重投与重投非死信记录都不写入。
pub async fn requeue_replaces_the_dead_letter_atomically_and_inherits_its_key(
    store: Store,
    other: Store,
) {
    let mut task = admission();
    task.idempotency = Some(*blake3::hash(task.id.to_string().as_bytes()).as_bytes());
    let dead = bury(&store, vec![task.clone()], KEPT).await[0];
    let replacement = |id| TaskAdmission { id, ..task.clone() };
    let first = TaskId::from_bytes(*uuid::Uuid::new_v4().as_bytes());
    let second = TaskId::from_bytes(*uuid::Uuid::new_v4().as_bytes());
    let (left, right) = tokio::join!(
        store.requeue_dead(dead, replacement(first)),
        other.requeue_dead(dead, replacement(second)),
    );
    assert_eq!(
        [left.unwrap(), right.unwrap()]
            .iter()
            .filter(|won| **won)
            .count(),
        1
    );
    let winner = if other.get(first).await.unwrap().is_some() {
        first
    } else {
        second
    };
    assert!(matches!(
        other.inspect(dead).await.unwrap(),
        Inspection::Absent
    ));
    assert!(other.list_dead(scan(None, 64)).await.unwrap().is_empty());
    assert_eq!(
        other
            .admit(replacement(TaskId::from_bytes(
                *uuid::Uuid::new_v4().as_bytes()
            )))
            .await
            .unwrap(),
        winner
    );
    let claimed = other.claim(claim(2)).await.unwrap();
    assert_eq!(
        claimed
            .iter()
            .map(|record| record.admission.id)
            .collect::<Vec<_>>(),
        [winner]
    );
    assert!(!store
        .requeue_dead(winner, replacement(first))
        .await
        .unwrap());
}

/// 清理让死信立即过期：列表不再含它，读成 `Expired`，之后由终态记录的回收删除；保留期到期的死信同样离开列表。
pub async fn purged_and_expired_dead_letters_leave_the_list_and_reach_prune(
    store: Store,
    other: Store,
) {
    let kept = bury(&store, vec![admission(), admission()], KEPT).await;
    bury(&store, vec![admission()], Duration::from_millis(50)).await;
    let actor = Actor::system();
    assert_eq!(
        other
            .purge_dead(vec![kept[0]], actor.clone())
            .await
            .unwrap(),
        1
    );
    assert_eq!(other.purge_dead(vec![kept[0]], actor).await.unwrap(), 0);
    tokio::time::sleep(Duration::from_millis(200)).await;
    let listed = other.list_dead(scan(None, 64)).await.unwrap();
    assert_eq!(
        listed.iter().map(|letter| letter.id).collect::<Vec<_>>(),
        [kept[1]]
    );
    assert!(matches!(
        other.inspect(kept[0]).await.unwrap(),
        Inspection::Expired { .. }
    ));
    let mut pruned = 0;
    loop {
        let removed = store.prune(64, Duration::ZERO).await.unwrap();
        if removed == 0 {
            break;
        }
        pruned += removed;
    }
    assert_eq!(pruned, 2);
    assert!(matches!(
        other.inspect(kept[0]).await.unwrap(),
        Inspection::Absent
    ));
    assert!(matches!(
        other.inspect(kept[1]).await.unwrap(),
        Inspection::Found(snapshot) if snapshot.status == TaskStatus::Dead
    ));
}
