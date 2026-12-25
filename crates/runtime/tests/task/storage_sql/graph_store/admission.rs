use super::{DatabaseFixture, child, children, definition, root};
use kxed_runtime::task::TaskMode;
use kxed_runtime::task::storage::{GraphAppendOutcome, GraphStore, TaskStore, TaskStoreError};

#[tokio::test]
async fn accepted_children_replay_without_duplicate_records_after_seal() {
    let fixture = DatabaseFixture::new().await;
    let root = root(&fixture, definition(TaskMode::MapReduce)).await;
    let first = child(root, 0, "first");
    assert_eq!(
        fixture
            .store
            .append_graph_child(first.clone())
            .await
            .unwrap(),
        GraphAppendOutcome::Inserted
    );
    assert!(fixture.store.seal_graph(root, 1).await.unwrap());
    let reconnected = fixture.reconnect().await;
    assert_eq!(
        reconnected.append_graph_child(first.clone()).await.unwrap(),
        GraphAppendOutcome::Existing
    );
    assert_eq!(
        reconnected
            .append_graph_child(child(root, 1, "second"))
            .await
            .unwrap(),
        GraphAppendOutcome::Sealed
    );
    let mut changed = first.clone();
    changed.task.input = "different".into();
    assert_eq!(
        reconnected.append_graph_child(changed).await,
        Err(TaskStoreError::IdempotencyConflict)
    );
    let mut reordered = first.clone();
    reordered.ordinal = 1;
    assert_eq!(
        reconnected.append_graph_child(reordered).await,
        Err(TaskStoreError::IdempotencyConflict)
    );
    assert_eq!(
        reconnected.seal_graph(root, 0).await,
        Err(TaskStoreError::IdempotencyConflict)
    );
    let results = reconnected
        .graph_children(children(root))
        .await
        .unwrap()
        .unwrap();
    assert_eq!(results.len(), 1);
    assert_eq!(results[0].task.admission.id, first.task.id);
}

#[tokio::test]
async fn child_keys_preserve_bytes_and_capacity_is_frozen_at_graph_creation() {
    let fixture = DatabaseFixture::new().await;
    let mut original = definition(TaskMode::Map);
    original.max_children = 4;
    let root = root(&fixture, original.clone()).await;
    let mut enlarged = original.clone();
    enlarged.max_children = 8;
    let stored = fixture
        .store
        .open_graph(root, enlarged)
        .await
        .unwrap()
        .unwrap();
    assert_eq!(stored.definition, original);
    for (ordinal, key) in ["key", "KEY", "key ", "key\0"].into_iter().enumerate() {
        assert_eq!(
            fixture
                .store
                .append_graph_child(child(root, ordinal as u32, key))
                .await
                .unwrap(),
            GraphAppendOutcome::Inserted
        );
    }
    assert_eq!(
        fixture
            .store
            .append_graph_child(child(root, 4, "extra"))
            .await
            .unwrap(),
        GraphAppendOutcome::Capacity
    );
    let records = fixture
        .store
        .graph_children(children(root))
        .await
        .unwrap()
        .unwrap();
    assert_eq!(
        records
            .iter()
            .map(|record| record.key.as_str())
            .collect::<Vec<_>>(),
        ["key", "KEY", "key ", "key\0"]
    );
    let mut incompatible = original;
    incompatible.child_type.version += 1;
    assert!(matches!(
        fixture.store.open_graph(root, incompatible).await,
        Err(TaskStoreError::IdempotencyConflict)
    ));
}

#[tokio::test]
async fn capacity_rejection_does_not_admit_a_child_or_consume_an_ordinal() {
    let fixture = DatabaseFixture::new().await;
    let mut limited = definition(TaskMode::Map);
    limited.max_bytes = 1032;
    let root = root(&fixture, limited).await;
    let oversized = child(root, 0, "too-long");
    assert_eq!(
        fixture
            .store
            .append_graph_child(oversized.clone())
            .await
            .unwrap(),
        GraphAppendOutcome::Capacity
    );
    assert!(
        fixture
            .store
            .get(oversized.task.id)
            .await
            .unwrap()
            .is_none()
    );
    assert_eq!(
        fixture
            .store
            .append_graph_child(child(root, 0, "a"))
            .await
            .unwrap(),
        GraphAppendOutcome::Inserted
    );
    let progress = fixture.store.graph_progress(root).await.unwrap().unwrap();
    assert_eq!(progress.graph.emitted, 1);
    assert_eq!(progress.graph.reserved_bytes, 1032);
}
