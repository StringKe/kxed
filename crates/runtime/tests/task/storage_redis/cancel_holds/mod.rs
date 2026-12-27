//! 取消运行中 Redis 任务时，互斥键与全局并发名额留到原持有者确认退出或租约到期再释放。

mod cross_service;

use crate::storage_contract::RETENTION;
use crate::support::{Fixture, admission, claim, declaration, until_async};
use kxed_core::audit::Actor;
use kxed_runtime::task::storage::{
    ClaimLimit, Exclusive, ExclusivePolicy, GraphChildAdmission, GraphDefinition, GraphStore,
    StoredTaskType, TaskAdmission, TaskClaim, TaskLease, TaskStore,
};
use kxed_runtime::task::{ChildKey, TaskMode, TaskStatus};
use std::time::Duration;

fn keyed(key: &str, mode: ExclusivePolicy) -> TaskAdmission {
    TaskAdmission {
        exclusive: Some(Exclusive::new(key, mode).unwrap()),
        ..admission()
    }
}

fn limited(owner: u8, lease_for: Duration, task_type: StoredTaskType) -> TaskClaim {
    TaskClaim {
        owner: [owner; 16],
        declarations: vec![task_type.clone()],
        limit: 64,
        lease_for,
        limits: vec![ClaimLimit {
            group: task_type.kind,
            declarations: vec![task_type],
            rate: None,
            global_concurrency: Some(1),
        }],
    }
}

async fn cancel_now(store: &dyn TaskStore, id: kxed_runtime::task::TaskId) -> TaskStatus {
    store
        .cancel(id, "cancelled".into(), RETENTION, Actor::system())
        .await
        .unwrap()
        .unwrap()
}

#[tokio::test]
#[ignore = "requires KXED_TEST_TASK_REDIS_URL"]
async fn cancelling_a_running_task_keeps_exclusive_and_slot_until_holder_exits() {
    let fixture = Fixture::new().await;
    let store = &fixture.store;
    let other = fixture.reconnect().await;
    let first = keyed("invoice:1", ExclusivePolicy::Queue);
    let queued = keyed("invoice:1", ExclusivePolicy::Queue);
    let skip = keyed("invoice:1", ExclusivePolicy::Skip);
    store.admit(first.clone()).await.unwrap();
    store.admit(queued.clone()).await.unwrap();
    let held = store
        .claim_rounds(limited(1, Duration::from_secs(10), declaration()))
        .await
        .unwrap();
    assert_eq!(held.tasks.len(), 1);
    let holder_id = held.tasks[0].admission.id;
    let waiting_id = if holder_id == first.id {
        queued.id
    } else {
        first.id
    };
    let lease = held.tasks[0].lease.unwrap();

    // 取消及重复取消写下终态，但仍保留互斥键与全局名额，Queue 留队、Skip 照常进 skipped 结算。
    assert_eq!(cancel_now(&other, holder_id).await, TaskStatus::Cancelled);
    assert_eq!(cancel_now(&other, holder_id).await, TaskStatus::Cancelled);
    assert!(
        other
            .claim_rounds(limited(2, Duration::from_secs(10), declaration()))
            .await
            .unwrap()
            .tasks
            .is_empty()
    );
    other.admit(skip.clone()).await.unwrap();
    let skipped = other.claim_rounds(claim(2)).await.unwrap();
    assert!(skipped.tasks.is_empty());
    assert_eq!(skipped.skipped.len(), 1);
    assert_eq!(skipped.skipped[0].admission.id, skip.id);
    assert!(
        other
            .finish(
                skipped.skipped[0].lease.unwrap(),
                TaskStatus::Cancelled,
                "skip".into(),
                RETENTION,
            )
            .await
            .unwrap()
    );
    assert!(
        other
            .claim_rounds(limited(2, Duration::from_secs(10), declaration()))
            .await
            .unwrap()
            .tasks
            .is_empty()
    );

    // 原持有者退出后交还租约返回 false，同时释放互斥键与全局名额。
    assert!(!store.release(lease).await.unwrap());
    let next = other
        .claim_rounds(limited(2, Duration::from_secs(10), declaration()))
        .await
        .unwrap();
    assert_eq!(next.tasks.len(), 1);
    assert_eq!(next.tasks[0].admission.id, waiting_id);

    // 刚跑完的 finish 撞上远端取消时同样返回 false 并释放占用。
    let next_lease = next.tasks[0].lease.unwrap();
    let third = keyed("invoice:1", ExclusivePolicy::Queue);
    store.admit(third.clone()).await.unwrap();
    assert_eq!(cancel_now(store, waiting_id).await, TaskStatus::Cancelled);
    assert!(
        store
            .claim_rounds(limited(1, Duration::from_secs(10), declaration()))
            .await
            .unwrap()
            .tasks
            .is_empty()
    );
    assert!(
        !other
            .finish(next_lease, TaskStatus::Succeeded, "done".into(), RETENTION)
            .await
            .unwrap()
    );
    let claimed_third = store
        .claim_rounds(limited(1, Duration::from_secs(10), declaration()))
        .await
        .unwrap();
    assert_eq!(claimed_third.tasks.len(), 1);
    assert_eq!(claimed_third.tasks[0].admission.id, third.id);
    other.close().await.unwrap();
    fixture.close().await;
}

#[tokio::test]
#[ignore = "requires KXED_TEST_TASK_REDIS_URL"]
async fn cancelling_a_queued_task_releases_immediately_without_waiting() {
    let fixture = Fixture::new().await;
    let store = &fixture.store;
    let first = keyed("invoice:queued", ExclusivePolicy::Queue);
    let second = keyed("invoice:queued", ExclusivePolicy::Queue);
    store.admit(first.clone()).await.unwrap();
    store.admit(second.clone()).await.unwrap();
    assert_eq!(cancel_now(store, first.id).await, TaskStatus::Cancelled);
    let claimed = store
        .claim_rounds(limited(1, Duration::from_secs(10), declaration()))
        .await
        .unwrap();
    assert_eq!(claimed.tasks.len(), 1);
    assert_eq!(claimed.tasks[0].admission.id, second.id);
    fixture.close().await;
}

#[tokio::test]
#[ignore = "requires KXED_TEST_TASK_REDIS_URL"]
async fn abandoned_cancelled_holder_hands_over_when_lease_expires() {
    let fixture = Fixture::new().await;
    let store = &fixture.store;
    let other = fixture.reconnect().await;
    let first = keyed("invoice:crash", ExclusivePolicy::Queue);
    let second = keyed("invoice:crash", ExclusivePolicy::Queue);
    store.admit(first.clone()).await.unwrap();
    store.admit(second.clone()).await.unwrap();
    let held = store
        .claim_rounds(limited(1, Duration::from_millis(250), declaration()))
        .await
        .unwrap();
    assert_eq!(held.tasks.len(), 1);
    let holder_id = held.tasks[0].admission.id;
    let waiting_id = if holder_id == first.id {
        second.id
    } else {
        first.id
    };
    assert_eq!(cancel_now(&other, holder_id).await, TaskStatus::Cancelled);
    assert!(
        other
            .claim_rounds(limited(2, Duration::from_secs(10), declaration()))
            .await
            .unwrap()
            .tasks
            .is_empty()
    );
    until_async(async || {
        let claimed = other
            .claim_rounds(limited(2, Duration::from_secs(10), declaration()))
            .await
            .unwrap();
        claimed.tasks.len() == 1 && claimed.tasks[0].admission.id == waiting_id
    })
    .await;
    other.close().await.unwrap();
    fixture.close().await;
}

#[tokio::test]
#[ignore = "requires KXED_TEST_TASK_REDIS_URL"]
async fn stale_generation_and_late_release_cannot_drop_newer_holds() {
    let fixture = Fixture::new().await;
    let store = &fixture.store;
    let other = fixture.reconnect().await;
    let first = keyed("invoice:gen", ExclusivePolicy::Queue);
    let second = keyed("invoice:gen", ExclusivePolicy::Queue);
    store.admit(first.clone()).await.unwrap();
    let gen1 = store
        .claim_rounds(limited(1, Duration::from_millis(120), declaration()))
        .await
        .unwrap()
        .tasks[0]
        .lease
        .unwrap();
    let mut gen2: Option<TaskLease> = None;
    until_async(async || {
        let claimed = other
            .claim_rounds(limited(2, Duration::from_secs(10), declaration()))
            .await
            .unwrap();
        if let Some(task) = claimed.tasks.into_iter().next() {
            gen2 = task.lease;
            true
        } else {
            false
        }
    })
    .await;
    let gen2 = gen2.unwrap();
    assert_eq!(gen2.generation, gen1.generation + 1);
    store.admit(second.clone()).await.unwrap();
    assert_eq!(cancel_now(store, first.id).await, TaskStatus::Cancelled);

    // 旧代次 gen1 迟到的 release 与 finish 都不得释放 gen2 的占用。
    assert!(!store.release(gen1).await.unwrap());
    assert!(
        !store
            .finish(gen1, TaskStatus::Succeeded, "late".into(), RETENTION)
            .await
            .unwrap()
    );
    assert!(
        store
            .claim_rounds(limited(3, Duration::from_secs(10), declaration()))
            .await
            .unwrap()
            .tasks
            .is_empty()
    );

    // 只有当前代次 gen2 退出交还后，second 才能接管；且再次迟到释放不得影响 second。
    assert!(!other.release(gen2).await.unwrap());
    let next = store
        .claim_rounds(limited(3, Duration::from_secs(10), declaration()))
        .await
        .unwrap();
    assert_eq!(next.tasks.len(), 1);
    assert_eq!(next.tasks[0].admission.id, second.id);
    assert!(!other.release(gen2).await.unwrap());
    let third = keyed("invoice:gen", ExclusivePolicy::Queue);
    other.admit(third).await.unwrap();
    assert!(
        other
            .claim_rounds(limited(4, Duration::from_secs(10), declaration()))
            .await
            .unwrap()
            .tasks
            .is_empty()
    );
    other.close().await.unwrap();
    fixture.close().await;
}

#[tokio::test]
#[ignore = "requires KXED_TEST_TASK_REDIS_URL"]
async fn cancelling_a_graph_root_keeps_running_child_holds_until_child_releases() {
    let fixture = Fixture::new().await;
    let store = &fixture.store;
    let other = fixture.reconnect().await;
    let mut child_type = declaration();
    child_type.kind += 1;
    store.admit(admission()).await.unwrap();
    let root = store
        .claim(claim(1))
        .await
        .unwrap()
        .pop()
        .unwrap()
        .lease
        .unwrap();
    let definition = GraphDefinition {
        mode: TaskMode::MapReduce,
        child_type: child_type.clone(),
        child_result_bytes: 64,
        max_children: 16,
        max_bytes: 1_048_576,
        max_in_flight: 2,
        reorder_window: 2,
        cancelled_child_result: "cancelled".into(),
    };
    store.open_graph(root, definition).await.unwrap().unwrap();
    let mut child_task = keyed("graph:exclusive", ExclusivePolicy::Queue);
    child_task.task_type = child_type.clone();
    let child_id = child_task.id;
    store
        .append_graph_child(GraphChildAdmission {
            root,
            ordinal: 0,
            key: ChildKey::new("0").unwrap(),
            task: child_task,
        })
        .await
        .unwrap();
    let claimed_child = store
        .claim_rounds(limited(2, Duration::from_secs(10), child_type.clone()))
        .await
        .unwrap();
    assert_eq!(claimed_child.tasks.len(), 1);
    let child_lease = claimed_child.tasks[0].lease.unwrap();

    // 外部任务共用互斥键与全局并发组，取消 root 后在 child 退出前不得被领走。
    let mut external = keyed("graph:exclusive", ExclusivePolicy::Queue);
    external.task_type = child_type.clone();
    other.admit(external.clone()).await.unwrap();
    assert_eq!(cancel_now(&other, root.id).await, TaskStatus::Cancelled);
    assert!(
        other
            .claim_rounds(limited(3, Duration::from_secs(10), child_type.clone()))
            .await
            .unwrap()
            .tasks
            .is_empty()
    );

    // 错误 owner 不能释放连带取消的子任务占用。
    let wrong_owner = TaskLease {
        owner: [9; 16],
        ..child_lease
    };
    assert!(!other.release(wrong_owner).await.unwrap());
    assert!(
        other
            .claim_rounds(limited(3, Duration::from_secs(10), child_type.clone()))
            .await
            .unwrap()
            .tasks
            .is_empty()
    );

    // 原持有者交还后占用释放，且子任务仍正常读出 Cancelled 终态而不损坏。
    assert!(!store.release(child_lease).await.unwrap());
    assert_eq!(
        other.get(child_id).await.unwrap().unwrap().status,
        TaskStatus::Cancelled
    );
    let next = other
        .claim_rounds(limited(3, Duration::from_secs(10), child_type))
        .await
        .unwrap();
    assert_eq!(next.tasks.len(), 1);
    assert_eq!(next.tasks[0].admission.id, external.id);
    other.close().await.unwrap();
    fixture.close().await;
}
