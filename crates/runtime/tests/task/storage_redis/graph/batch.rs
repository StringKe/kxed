use super::*;
use kxed_runtime::task::storage::{GRAPH_APPEND_BATCH, GraphChildBatch, GraphChildEntry};
use std::ops::Range;

fn batch(root: TaskLease, ordinals: Range<u32>) -> GraphChildBatch {
    let children = ordinals
        .map(|ordinal| {
            let child = child(root, ordinal);
            GraphChildEntry {
                ordinal,
                key: child.key,
                task: child.task,
            }
        })
        .collect();
    GraphChildBatch { root, children }
}

async fn emitted(fixture: &Fixture, root: TaskLease) -> u32 {
    let progress = fixture.store.graph_progress(root).await.unwrap().unwrap();
    progress.graph.emitted
}

#[tokio::test]
#[ignore = "requires KXED_TEST_TASK_REDIS_URL"]
async fn one_script_call_admits_a_full_batch_and_replays_overlapping_prefixes() {
    let fixture = Fixture::new().await;
    let root = root(&fixture).await;
    let full = GRAPH_APPEND_BATCH as u32;
    let first = batch(root, 0..full);
    assert_eq!(
        fixture
            .store
            .append_graph_children(first.clone())
            .await
            .unwrap(),
        GraphAppendOutcome::Inserted
    );
    let reconnected = fixture.reconnect().await;
    assert_eq!(
        reconnected
            .append_graph_children(first.clone())
            .await
            .unwrap(),
        GraphAppendOutcome::Existing
    );
    let overlap = GraphChildBatch {
        root,
        children: first.children[60..]
            .iter()
            .cloned()
            .chain(batch(root, full..full + 6).children)
            .collect(),
    };
    assert_eq!(
        reconnected.append_graph_children(overlap).await.unwrap(),
        GraphAppendOutcome::Inserted
    );
    let mut changed = first.clone();
    changed.children[3].task.input = "changed".into();
    assert_eq!(
        reconnected.append_graph_children(changed).await,
        Err(TaskStoreError::IdempotencyConflict)
    );
    let next = batch(root, full + 6..full + 8);
    fixture
        .store
        .admit(next.children[1].task.clone())
        .await
        .unwrap();
    assert_eq!(
        fixture.store.append_graph_children(next.clone()).await,
        Err(TaskStoreError::IdempotencyConflict)
    );
    assert!(
        fixture
            .store
            .get(next.children[0].task.id)
            .await
            .unwrap()
            .is_none()
    );
    assert_eq!(emitted(&fixture, root).await, full + 6);
    reconnected.close().await.unwrap();
    fixture.close().await;
}

#[tokio::test]
#[ignore = "requires KXED_TEST_TASK_REDIS_URL"]
async fn capacity_seal_and_fencing_reject_the_whole_batch() {
    let fixture = Fixture::new().await;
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
    let mut limited = definition();
    limited.max_children = 2;
    fixture.store.open_graph(tiny, limited).await.unwrap();
    let too_many = batch(tiny, 0..3);
    assert_eq!(
        fixture
            .store
            .append_graph_children(too_many.clone())
            .await
            .unwrap(),
        GraphAppendOutcome::Capacity
    );
    for child in &too_many.children {
        assert!(fixture.store.get(child.task.id).await.unwrap().is_none());
    }
    assert_eq!(emitted(&fixture, tiny).await, 0);
    let accepted = batch(tiny, 0..2);
    assert_eq!(
        fixture
            .store
            .append_graph_children(accepted.clone())
            .await
            .unwrap(),
        GraphAppendOutcome::Inserted
    );
    let mut stale = tiny;
    stale.generation += 1;
    assert_eq!(
        fixture
            .store
            .append_graph_children(batch(stale, 2..3))
            .await
            .unwrap(),
        GraphAppendOutcome::Fenced
    );
    assert!(fixture.store.seal_graph(tiny, 2).await.unwrap());
    let mut mixed = batch(tiny, 2..3);
    mixed.children.insert(0, accepted.children[1].clone());
    assert_eq!(
        fixture
            .store
            .append_graph_children(mixed.clone())
            .await
            .unwrap(),
        GraphAppendOutcome::Sealed
    );
    assert!(
        fixture
            .store
            .get(mixed.children[1].task.id)
            .await
            .unwrap()
            .is_none()
    );
    assert_eq!(emitted(&fixture, tiny).await, 2);
    fixture.close().await;
}
