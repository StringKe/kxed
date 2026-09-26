use super::{checkpoint, child, child_claim, children, definition, root, DatabaseFixture};
use crate::support::{admission, claim};
use kxed_task::storage::{GraphAppendOutcome, GraphPhase, GraphStore, TaskStore, TaskStoreError};
use kxed_task::{TaskMode, TaskStatus};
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
        Err(TaskStoreError::IdempotencyConflict)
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
    assert!(!fixture.store.begin_graph_reduce(root).await.unwrap());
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
    assert!(other
        .checkpoint_graph_map(checkpoint(root, 1))
        .await
        .unwrap());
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

#[tokio::test]
async fn a_replaced_root_owner_cannot_change_or_read_the_graph() {
    let fixture = DatabaseFixture::new().await;
    let root = root(&fixture, definition(TaskMode::MapReduce)).await;
    fixture.store.release(root).await.unwrap();
    let next = fixture.store.claim(claim(2)).await.unwrap()[0]
        .lease
        .unwrap();
    assert!(next.generation > root.generation);
    assert!(!fixture.store.seal_graph(root, 0).await.unwrap());
    assert!(!fixture
        .store
        .checkpoint_graph_map(checkpoint(root, 0))
        .await
        .unwrap());
    assert!(!fixture.store.begin_graph_reduce(root).await.unwrap());
    assert!(fixture.store.graph_progress(root).await.unwrap().is_none());
    assert!(fixture
        .store
        .graph_children(children(root))
        .await
        .unwrap()
        .is_none());
    assert_eq!(
        fixture
            .store
            .append_graph_child(child(root, 0, "old"))
            .await
            .unwrap(),
        GraphAppendOutcome::Fenced
    );
    assert!(fixture
        .store
        .open_graph(root, definition(TaskMode::MapReduce))
        .await
        .unwrap()
        .is_none());
    assert_eq!(
        fixture
            .store
            .append_graph_child(child(next, 0, "new"))
            .await
            .unwrap(),
        GraphAppendOutcome::Inserted
    );
}

#[tokio::test]
async fn a_released_graph_root_is_queued_and_returns_to_its_phase_on_reopen() {
    let fixture = DatabaseFixture::new().await;
    let definition = definition(TaskMode::MapReduce);
    let root = root(&fixture, definition.clone()).await;
    fixture
        .store
        .append_graph_child(child(root, 0, "child"))
        .await
        .unwrap();
    fixture.store.seal_graph(root, 1).await.unwrap();
    fixture
        .store
        .checkpoint_graph_map(checkpoint(root, 1))
        .await
        .unwrap();
    let status = || async { fixture.store.get(root.id).await.unwrap().unwrap().status };
    assert!(fixture.store.release(root).await.unwrap());
    assert_eq!(status().await, TaskStatus::Queued);
    let claimed = fixture.store.claim(claim(2)).await.unwrap().pop().unwrap();
    fixture
        .store
        .open_graph(claimed.lease.unwrap(), definition)
        .await
        .unwrap()
        .unwrap();
    assert_eq!(status().await, TaskStatus::WaitingChildren);
}

#[tokio::test]
async fn an_expired_graph_root_is_taken_over_in_its_phase() {
    let fixture = DatabaseFixture::new().await;
    fixture.store.admit(admission()).await.unwrap();
    let mut short = claim(1);
    short.lease_for = Duration::from_millis(80);
    let root = fixture.store.claim(short).await.unwrap()[0].lease.unwrap();
    fixture
        .store
        .open_graph(root, definition(TaskMode::Map))
        .await
        .unwrap()
        .unwrap();
    tokio::time::sleep(Duration::from_millis(120)).await;
    let taken = fixture.store.claim(claim(2)).await.unwrap().pop().unwrap();
    assert_eq!(taken.status, TaskStatus::Mapping);
    let stored = fixture.store.get(root.id).await.unwrap().unwrap();
    assert_eq!(stored.status, TaskStatus::Mapping);
}

#[tokio::test]
async fn cancelling_the_root_atomically_revokes_unfinished_children() {
    let fixture = DatabaseFixture::new().await;
    let root = root(&fixture, definition(TaskMode::Map)).await;
    let request = child(root, 0, "child");
    fixture
        .store
        .append_graph_child(request.clone())
        .await
        .unwrap();
    let lease = fixture.store.claim(child_claim(2)).await.unwrap()[0]
        .lease
        .unwrap();
    let ttl = Duration::from_secs(10);
    fixture
        .store
        .cancel(
            root.id,
            "root-cancelled".into(),
            ttl,
            kxed_core::audit::Actor::system(),
        )
        .await
        .unwrap();
    let stored = fixture.store.get(request.task.id).await.unwrap().unwrap();
    assert_eq!(stored.status, TaskStatus::Cancelled);
    assert_eq!(stored.result.unwrap(), "child-cancelled");
    assert!(!fixture.store.renew(lease, ttl).await.unwrap());
    assert!(!fixture
        .store
        .finish(lease, TaskStatus::Succeeded, "late".into(), ttl)
        .await
        .unwrap());
    assert!(fixture
        .store
        .claim(child_claim(3))
        .await
        .unwrap()
        .is_empty());
}
