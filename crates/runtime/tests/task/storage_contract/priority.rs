use super::{admission, claim, Store};
use kxed_runtime::task::storage::{StoredTaskType, TaskAdmission, TaskClaim};
use kxed_runtime::task::{TaskId, TaskPriority};

fn task(priority: TaskPriority, due_unix_ms: i64) -> TaskAdmission {
    TaskAdmission {
        priority,
        due_unix_ms,
        scheduled: due_unix_ms > 0,
        ..admission()
    }
}

async fn claim_one(store: &Store, owner: u8) -> Option<(TaskId, TaskPriority)> {
    let claimed = store
        .claim(TaskClaim {
            limit: 1,
            ..claim(owner)
        })
        .await
        .unwrap();
    claimed
        .first()
        .map(|record| (record.admission.id, record.admission.priority))
}

/// 后接纳的高优先级先于先接纳的低优先级被领取，同一优先级按到期时刻；优先级随记录持久化。
pub async fn higher_priority_is_claimed_first_and_survives_reconnection(
    store: Store,
    other: Store,
) {
    use TaskPriority::{High, Low, Normal};
    let order = [(Low, 1), (Normal, 2), (High, 4), (High, 3), (Normal, 1)];
    let mut ids = Vec::new();
    for (priority, due) in order {
        let task = task(priority, due);
        ids.push(task.id);
        store.admit(task).await.unwrap();
    }
    assert_eq!(
        other.get(ids[2]).await.unwrap().unwrap().admission.priority,
        High
    );
    let mut claimed = Vec::new();
    for owner in 1..=5 {
        claimed.push(claim_one(&other, owner).await.unwrap());
    }
    assert_eq!(
        claimed,
        [
            (ids[3], High),
            (ids[2], High),
            (ids[4], Normal),
            (ids[1], Normal),
            (ids[0], Low),
        ]
    );
    assert_eq!(claim_one(&other, 6).await, None);
}

/// 未到期的高优先级记录不挡住已到期的低优先级记录。
pub async fn a_future_high_priority_task_does_not_block_due_low_priority_work(
    store: Store,
    other: Store,
) {
    let now = store.clock().await.unwrap();
    let future = task(TaskPriority::High, now + 3_600_000);
    store.admit(future.clone()).await.unwrap();
    let due = task(TaskPriority::Low, 0);
    store.admit(due.clone()).await.unwrap();
    assert_eq!(
        claim_one(&other, 1).await,
        Some((due.id, TaskPriority::Low))
    );
    assert_eq!(claim_one(&other, 2).await, None);
}

/// 一次领取覆盖多个声明时，所有声明的高优先级都先于任何声明的低优先级。
pub async fn priority_orders_claims_across_declarations(store: Store, other: Store) {
    let second = StoredTaskType {
        kind: 420,
        name: "store_contract_priority_other".into(),
        version: 1,
    };
    let low = task(TaskPriority::Low, 0);
    let high = TaskAdmission {
        task_type: second.clone(),
        ..task(TaskPriority::High, 0)
    };
    store.admit(low.clone()).await.unwrap();
    store.admit(high.clone()).await.unwrap();
    let both = TaskClaim {
        limit: 1,
        declarations: vec![low.task_type.clone(), second],
        ..claim(1)
    };
    let first = other.claim(both.clone()).await.unwrap();
    assert_eq!(first[0].admission.id, high.id);
    let next = other
        .claim(TaskClaim {
            owner: [2; 16],
            ..both
        })
        .await
        .unwrap();
    assert_eq!(next[0].admission.id, low.id);
}
