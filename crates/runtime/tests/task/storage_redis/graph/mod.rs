use super::support::{Fixture, admission, claim};
use kxed_runtime::task::storage::{
    GraphAppendOutcome, GraphChildAdmission, GraphChildrenQuery, GraphDefinition,
    GraphMapCheckpoint, GraphStore, TaskLease, TaskStore, TaskStoreError,
};
use kxed_runtime::task::{ChildKey, TaskMode, TaskStatus};
use std::time::Duration;

fn definition() -> GraphDefinition {
    let mut child_type = super::support::declaration();
    child_type.kind += 1;
    GraphDefinition {
        mode: TaskMode::MapReduce,
        child_type,
        child_result_bytes: 64,
        max_children: 256,
        max_bytes: 1_048_576,
        max_in_flight: 2,
        reorder_window: 2,
        cancelled_child_result: "cancelled".into(),
    }
}

async fn root(fixture: &Fixture) -> TaskLease {
    fixture.store.admit(admission()).await.unwrap();
    let root = fixture
        .store
        .claim(claim(1))
        .await
        .unwrap()
        .pop()
        .unwrap()
        .lease
        .unwrap();
    fixture
        .store
        .open_graph(root, definition())
        .await
        .unwrap()
        .unwrap();
    root
}

fn child(root: TaskLease, ordinal: u32) -> GraphChildAdmission {
    let mut task = admission();
    task.task_type = definition().child_type;
    GraphChildAdmission {
        root,
        ordinal,
        key: ChildKey::new(ordinal.to_string()).unwrap(),
        task,
    }
}

#[tokio::test]
#[ignore = "requires KXED_TEST_TASK_REDIS_URL"]
async fn map_reduce_replay_bounds_order_and_state_survive_reconnection() {
    let fixture = Fixture::new().await;
    let root = root(&fixture).await;
    let first = child(root, 0);
    assert_eq!(
        fixture
            .store
            .append_graph_child(first.clone())
            .await
            .unwrap(),
        GraphAppendOutcome::Inserted
    );
    assert_eq!(
        fixture
            .store
            .append_graph_child(first.clone())
            .await
            .unwrap(),
        GraphAppendOutcome::Existing
    );
    let mut conflict = first.clone();
    conflict.task.input = "changed".into();
    assert_eq!(
        fixture.store.append_graph_child(conflict).await,
        Err(TaskStoreError::IdempotencyConflict)
    );
    for ordinal in 1..4 {
        fixture
            .store
            .append_graph_child(child(root, ordinal))
            .await
            .unwrap();
    }
    fixture.store.seal_graph(root, 4).await.unwrap();
    assert_eq!(
        fixture.store.append_graph_child(first).await.unwrap(),
        GraphAppendOutcome::Existing
    );
    assert_eq!(
        fixture
            .store
            .append_graph_child(child(root, 4))
            .await
            .unwrap(),
        GraphAppendOutcome::Sealed
    );
    fixture
        .store
        .checkpoint_graph_map(GraphMapCheckpoint {
            root,
            emitted: 4,
            mapper_state: Some("mapper-state".into()),
        })
        .await
        .unwrap();
    let other = fixture.reconnect().await;
    assert_eq!(
        other
            .graph_progress(root)
            .await
            .unwrap()
            .unwrap()
            .graph
            .mapper_state,
        Some("mapper-state".into())
    );
    let mut request = claim(2);
    request.declarations = vec![definition().child_type];
    let pair = other.claim(request.clone()).await.unwrap();
    assert_eq!(pair.len(), 2);
    assert!(
        fixture
            .store
            .claim(request.clone())
            .await
            .unwrap()
            .is_empty()
    );
    let children = other
        .graph_children(GraphChildrenQuery {
            root,
            after: None,
            limit: 4,
        })
        .await
        .unwrap()
        .unwrap();
    let first_id = children[0].task.admission.id;
    let second_id = children[1].task.admission.id;
    let second = pair
        .iter()
        .find(|task| task.admission.id == second_id)
        .unwrap()
        .lease
        .unwrap();
    other
        .finish(
            second,
            TaskStatus::Succeeded,
            "child-result".into(),
            Duration::from_secs(1),
        )
        .await
        .unwrap();
    assert!(other.claim(request.clone()).await.unwrap().is_empty());
    let first = pair
        .iter()
        .find(|task| task.admission.id == first_id)
        .unwrap()
        .lease
        .unwrap();
    other
        .finish(
            first,
            TaskStatus::Succeeded,
            "child-result".into(),
            Duration::from_secs(1),
        )
        .await
        .unwrap();
    for task in other.claim(request).await.unwrap() {
        other
            .finish(
                task.lease.unwrap(),
                TaskStatus::Succeeded,
                "child-result".into(),
                Duration::from_secs(1),
            )
            .await
            .unwrap();
    }
    assert_eq!(
        other
            .graph_progress(root)
            .await
            .unwrap()
            .unwrap()
            .terminal_children,
        4
    );
    assert_eq!(
        other
            .finish(
                root,
                TaskStatus::Succeeded,
                "root-result".into(),
                Duration::from_secs(1)
            )
            .await,
        Err(TaskStoreError::InvalidRecord)
    );
    assert!(other.begin_graph_reduce(root).await.unwrap());
    assert!(
        other
            .finish(
                root,
                TaskStatus::Succeeded,
                "root-result".into(),
                Duration::from_secs(1)
            )
            .await
            .unwrap()
    );
    other.close().await.unwrap();
    fixture.close().await;
}

mod admission;
mod batch;
mod integrity;
mod parking;
mod quarantine;
mod retention;
mod takeover;
