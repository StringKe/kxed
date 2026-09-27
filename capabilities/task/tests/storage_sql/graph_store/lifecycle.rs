use super::{checkpoint, child, child_claim, children, definition, root, DatabaseFixture};
use crate::support::{admission, claim};
use kxed_task::storage::{GraphPhase, GraphStore, TaskStore, TaskStoreError};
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
