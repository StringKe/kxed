use super::{DatabaseFixture, checkpoint, child, child_claim, children, definition, root};
use crate::service_support::{UNTESTED_LEASE, until_async};
use crate::support::{admission, claim};
use kxed_core::audit::Actor;
use kxed_runtime::task::storage::{GraphPhase, GraphStore, TaskStore, TaskStoreError};
use kxed_runtime::task::{TaskMode, TaskStatus};
use sea_orm::sea_query::{Expr, ExprTrait, Query};
use sea_orm::{ConnectionTrait, TransactionTrait};
use std::time::Duration;

#[tokio::test]
async fn post_map_state_and_ordered_results_survive_reconnection_and_reduce_replay() {
    let fixture = DatabaseFixture::new().await;
    let root = root(&fixture, definition(TaskMode::MapReduce)).await;
    let request = child(root, 0, "first");
    fixture
        .store
        .append_graph_child(request.clone())
        .await
        .unwrap();
    assert_eq!(
        fixture
            .store
            .checkpoint_graph_map(checkpoint(root, 1))
            .await,
        Err(TaskStoreError::InvalidRecord)
    );
    fixture.store.seal_graph(root, 1).await.unwrap();
    fixture
        .store
        .checkpoint_graph_map(checkpoint(root, 1))
        .await
        .unwrap();
    assert_eq!(
        fixture.store.get(root.id).await.unwrap().unwrap().status,
        TaskStatus::WaitingChildren
    );
    assert_eq!(
        fixture.store.begin_graph_reduce(root).await,
        Err(TaskStoreError::InvalidRecord)
    );
    let lease = fixture.store.claim(child_claim(2)).await.unwrap()[0]
        .lease
        .unwrap();
    fixture
        .store
        .finish(
            lease,
            TaskStatus::Succeeded,
            "result".into(),
            Duration::from_secs(10),
        )
        .await
        .unwrap();
    let other = fixture.reconnect().await;
    assert!(other.begin_graph_reduce(root).await.unwrap());
    assert!(
        other
            .checkpoint_graph_map(checkpoint(root, 1))
            .await
            .unwrap()
    );
    let graph = other.graph_progress(root).await.unwrap().unwrap();
    assert_eq!(graph.graph.phase, GraphPhase::Reducing);
    assert_eq!(graph.graph.mapper_state.unwrap(), "post-map-state");
    assert_eq!(
        other.get(root.id).await.unwrap().unwrap().status,
        TaskStatus::Reducing
    );
    for _ in 0..2 {
        let outcomes = other.graph_children(children(root)).await.unwrap().unwrap();
        assert_eq!(outcomes[0].task.result.as_ref().unwrap(), "result");
    }
}

/// 关闭子任务只锁住这张图的子任务行，同一 namespace 里被别的事务持有的无关行不能挡住 root 结算。
#[tokio::test]
#[ignore = "requires KXED_TEST_TASK_DATABASE_URL (PostgreSQL or MySQL)"]
async fn closing_graph_children_does_not_wait_for_unrelated_locked_rows() {
    let fixture = crate::support::row_lock_fixture().await;
    let root = root(&fixture, definition(TaskMode::Map)).await;
    let request = child(root, 0, "first");
    let child_id = request.task.id;
    fixture.store.append_graph_child(request).await.unwrap();
    let bystander = fixture.store.admit(admission()).await.unwrap();
    let blocker = fixture.database.begin().await.unwrap();
    let lock = Query::select()
        .column("id")
        .from("kxed_task_records")
        .and_where(Expr::col("namespace").eq(fixture.namespace.clone()))
        .and_where(Expr::col("id").eq(bystander.to_string()))
        .lock_exclusive()
        .to_owned();
    assert!(blocker.query_one(&lock).await.unwrap().is_some());
    let other = fixture.reconnect().await;
    let cancel = other.cancel(
        root.id,
        "cancelled".into(),
        Duration::from_secs(10),
        Actor::system(),
    );
    let status = tokio::time::timeout(kxed_core::testing::EVENT_LIMIT, cancel)
        .await
        .expect("closing graph children waited for an unrelated locked row")
        .unwrap();
    assert_eq!(status, Some(TaskStatus::Cancelled));
    blocker.rollback().await.unwrap();
    let closed = fixture.store.get(child_id).await.unwrap().unwrap();
    assert_eq!(closed.status, TaskStatus::Cancelled);
    let untouched = fixture.store.get(bystander).await.unwrap().unwrap();
    assert!(!untouched.status.is_terminal());
}

#[tokio::test]
async fn an_expired_graph_root_is_taken_over_in_its_phase() {
    let fixture = DatabaseFixture::new().await;
    fixture.store.admit(admission()).await.unwrap();
    let mut long = claim(1);
    long.lease_for = UNTESTED_LEASE;
    let root = fixture.store.claim(long).await.unwrap()[0].lease.unwrap();
    fixture
        .store
        .open_graph(root, definition(TaskMode::Map))
        .await
        .unwrap()
        .unwrap();
    assert!(fixture.store.claim(claim(2)).await.unwrap().is_empty());
    assert!(
        fixture
            .store
            .renew(root, Duration::from_millis(1))
            .await
            .unwrap()
    );
    let mut taken = None;
    until_async(async || {
        taken = fixture.store.claim(claim(2)).await.unwrap().pop();
        taken.is_some()
    })
    .await;
    assert_eq!(taken.unwrap().status, TaskStatus::Mapping);
    let stored = fixture.store.get(root.id).await.unwrap().unwrap();
    assert_eq!(stored.status, TaskStatus::Mapping);
}
