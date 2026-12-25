use super::{DatabaseFixture, checkpoint, child, definition, root};
use kxed_runtime::task::storage::{GraphMapCheckpoint, GraphStore, TaskStore, TaskStoreError};
use kxed_runtime::task::{TaskMode, TaskStatus};
use std::time::Duration;

#[tokio::test]
async fn success_requires_completed_mapping_and_reduction_while_failure_closes_children() {
    let fixture = DatabaseFixture::new().await;
    let root = root(&fixture, definition(TaskMode::MapReduce)).await;
    let ttl = Duration::from_secs(10);
    assert_eq!(
        fixture.store.get(root.id).await.unwrap().unwrap().status,
        TaskStatus::Mapping
    );
    assert_eq!(
        fixture
            .store
            .finish(root, TaskStatus::Succeeded, "early".into(), ttl)
            .await,
        Err(TaskStoreError::InvalidRecord)
    );
    assert_eq!(
        fixture.store.get(root.id).await.unwrap().unwrap().status,
        TaskStatus::Mapping
    );
    fixture.store.seal_graph(root, 0).await.unwrap();
    fixture
        .store
        .checkpoint_graph_map(checkpoint(root, 0))
        .await
        .unwrap();
    assert_eq!(
        fixture
            .store
            .finish(root, TaskStatus::Succeeded, "early".into(), ttl)
            .await,
        Err(TaskStoreError::InvalidRecord)
    );
    fixture.store.begin_graph_reduce(root).await.unwrap();
    assert!(
        fixture
            .store
            .finish(root, TaskStatus::Succeeded, "done".into(), ttl)
            .await
            .unwrap()
    );

    let failed = super::root(&fixture, definition(TaskMode::Map)).await;
    let request = child(failed, 0, "unfinished");
    fixture
        .store
        .append_graph_child(request.clone())
        .await
        .unwrap();
    fixture
        .store
        .finish(failed, TaskStatus::Failed, "mapper-failed".into(), ttl)
        .await
        .unwrap();
    assert_eq!(
        fixture
            .store
            .get(request.task.id)
            .await
            .unwrap()
            .unwrap()
            .status,
        TaskStatus::Cancelled
    );
}

#[tokio::test]
async fn map_and_mapreduce_have_distinct_checkpoint_requirements() {
    let fixture = DatabaseFixture::new().await;
    let root = root(&fixture, definition(TaskMode::Map)).await;
    fixture.store.seal_graph(root, 0).await.unwrap();
    assert_eq!(
        fixture
            .store
            .checkpoint_graph_map(checkpoint(root, 0))
            .await,
        Err(TaskStoreError::InvalidRecord)
    );
    fixture
        .store
        .checkpoint_graph_map(GraphMapCheckpoint {
            root,
            emitted: 0,
            mapper_state: None,
        })
        .await
        .unwrap();
    assert_eq!(
        fixture.store.begin_graph_reduce(root).await,
        Err(TaskStoreError::InvalidRecord)
    );
    assert!(
        fixture
            .store
            .finish(
                root,
                TaskStatus::Succeeded,
                "empty-map".into(),
                Duration::from_secs(10)
            )
            .await
            .unwrap()
    );
}
