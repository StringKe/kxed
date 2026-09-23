use super::*;

#[tokio::test]
#[ignore = "requires KXED_TEST_TASK_REDIS_URL"]
async fn admission_does_not_adopt_standalone_tasks_or_spend_rejected_capacity() {
    let fixture = Fixture::new().await;
    let root = root(&fixture).await;
    let collision = child(root, 0);
    fixture.store.admit(collision.task.clone()).await.unwrap();
    assert_eq!(
        fixture.store.append_graph_child(collision).await,
        Err(TaskStoreError::IdempotencyConflict)
    );
    assert_eq!(
        fixture
            .store
            .graph_progress(root)
            .await
            .unwrap()
            .unwrap()
            .graph
            .emitted,
        0
    );
    fixture.store.admit(admission()).await.unwrap();
    let tiny = fixture
        .store
        .claim(claim(2))
        .await
        .unwrap()
        .pop()
        .unwrap()
        .lease
        .unwrap();
    let mut capacity = definition();
    capacity.max_bytes = 1;
    fixture.store.open_graph(tiny, capacity).await.unwrap();
    let rejected = child(tiny, 0);
    assert_eq!(
        fixture
            .store
            .append_graph_child(rejected.clone())
            .await
            .unwrap(),
        GraphAppendOutcome::Capacity
    );
    assert!(fixture.store.get(rejected.task.id).await.unwrap().is_none());
    let progress = fixture.store.graph_progress(tiny).await.unwrap().unwrap();
    assert_eq!(
        (progress.graph.emitted, progress.graph.reserved_bytes),
        (0, 0)
    );
    fixture.close().await;
}
