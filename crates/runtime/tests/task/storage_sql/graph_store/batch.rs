use super::{child, children, definition, root, DatabaseFixture};
use bytes::Bytes;
use kxed_runtime::task::storage::{
    GraphAppendOutcome, GraphChildAdmission, GraphChildBatch, GraphChildEntry, GraphStore,
    TaskLease, TaskStore, TaskStoreError, GRAPH_APPEND_BATCH, GRAPH_APPEND_BATCH_BYTES,
    MAX_STORED_TASK_BYTES,
};
use kxed_runtime::task::TaskMode;

fn batch(root: TaskLease, first: u32, keys: &[&str]) -> GraphChildBatch {
    let children = (first..)
        .zip(keys)
        .map(|(ordinal, key)| {
            let child = child(root, ordinal, key);
            GraphChildEntry {
                ordinal,
                key: child.key,
                task: child.task,
            }
        })
        .collect();
    GraphChildBatch { root, children }
}

async fn emitted(store: &impl GraphStore, root: TaskLease) -> (u32, u64) {
    let graph = store.graph_progress(root).await.unwrap().unwrap().graph;
    (graph.emitted, graph.reserved_bytes)
}

#[tokio::test]
async fn batches_commit_together_and_replay_overlapping_prefixes() {
    let fixture = DatabaseFixture::new().await;
    let root = root(&fixture, definition(TaskMode::MapReduce)).await;
    let first = batch(root, 0, &["a", "b", "c", "d"]);
    assert_eq!(
        fixture
            .store
            .append_graph_children(first.clone())
            .await
            .unwrap(),
        GraphAppendOutcome::Inserted
    );
    assert_eq!(emitted(&fixture.store, root).await, (4, 4 * 1032));
    let reconnected = fixture.reconnect().await;
    assert_eq!(
        reconnected
            .append_graph_children(first.clone())
            .await
            .unwrap(),
        GraphAppendOutcome::Existing
    );
    let replayed = &first.children[1];
    let single = GraphChildAdmission {
        root,
        ordinal: replayed.ordinal,
        key: replayed.key.clone(),
        task: replayed.task.clone(),
    };
    assert_eq!(
        reconnected.append_graph_child(single).await.unwrap(),
        GraphAppendOutcome::Existing
    );
    let overlap = GraphChildBatch {
        root,
        children: first.children[2..]
            .iter()
            .cloned()
            .chain(batch(root, 4, &["e", "f"]).children)
            .collect(),
    };
    assert_eq!(
        reconnected.append_graph_children(overlap).await.unwrap(),
        GraphAppendOutcome::Inserted
    );
    let mut changed = first.clone();
    changed.children[3].task.input = "different".into();
    assert_eq!(
        reconnected.append_graph_children(changed).await,
        Err(TaskStoreError::IdempotencyConflict)
    );
    assert_eq!(
        reconnected
            .append_graph_children(batch(root, 6, &["a"]))
            .await,
        Err(TaskStoreError::IdempotencyConflict)
    );
    assert_eq!(emitted(&reconnected, root).await, (6, 6 * 1032));
    let records = reconnected
        .graph_children(children(root))
        .await
        .unwrap()
        .unwrap();
    assert_eq!(
        records
            .iter()
            .map(|record| record.key.as_str())
            .collect::<Vec<_>>(),
        ["a", "b", "c", "d", "e", "f"]
    );
    assert_eq!(records[0].task.admission.id, first.children[0].task.id);
}

#[tokio::test]
async fn rejected_batches_leave_no_records_or_capacity() {
    let fixture = DatabaseFixture::new().await;
    let mut limited = definition(TaskMode::Map);
    limited.max_children = 4;
    limited.max_bytes = 3 * 1032;
    let root = root(&fixture, limited).await;
    let too_many = batch(root, 0, &["a", "b", "c", "d", "e"]);
    let too_large = batch(root, 0, &["a", "b", "c", "d"]);
    for rejected in [&too_many, &too_large] {
        assert_eq!(
            fixture
                .store
                .append_graph_children(rejected.clone())
                .await
                .unwrap(),
            GraphAppendOutcome::Capacity
        );
    }
    for child in too_many.children.iter().chain(&too_large.children) {
        assert!(fixture.store.get(child.task.id).await.unwrap().is_none());
    }
    assert_eq!(emitted(&fixture.store, root).await, (0, 0));
    let accepted = batch(root, 0, &["a", "b", "c"]);
    assert_eq!(
        fixture
            .store
            .append_graph_children(accepted.clone())
            .await
            .unwrap(),
        GraphAppendOutcome::Inserted
    );
    let mut stale = root;
    stale.generation += 1;
    let fenced = batch(stale, 3, &["d"]);
    assert_eq!(
        fixture
            .store
            .append_graph_children(fenced.clone())
            .await
            .unwrap(),
        GraphAppendOutcome::Fenced
    );
    assert!(fixture.store.seal_graph(root, 3).await.unwrap());
    let mut mixed = batch(root, 3, &["d"]);
    mixed.children.insert(0, accepted.children[2].clone());
    assert_eq!(
        fixture
            .store
            .append_graph_children(mixed.clone())
            .await
            .unwrap(),
        GraphAppendOutcome::Sealed
    );
    for child in fenced.children.iter().chain(&mixed.children[1..]) {
        assert!(fixture.store.get(child.task.id).await.unwrap().is_none());
    }
    assert_eq!(
        fixture.store.append_graph_children(accepted).await.unwrap(),
        GraphAppendOutcome::Existing
    );
    assert_eq!(emitted(&fixture.store, root).await, (3, 3 * 1032));
}

#[tokio::test]
async fn malformed_batches_are_rejected_before_storage() {
    let fixture = DatabaseFixture::new().await;
    let root = root(&fixture, definition(TaskMode::Map)).await;
    let empty = GraphChildBatch {
        root,
        children: Vec::new(),
    };
    let mut gap = batch(root, 0, &["a", "b"]);
    gap.children[1].ordinal = 2;
    let mut repeated = batch(root, 0, &["a", "b"]);
    repeated.children[1].key = repeated.children[0].key.clone();
    let names: Vec<String> = (0..=GRAPH_APPEND_BATCH)
        .map(|key| key.to_string())
        .collect();
    let names: Vec<&str> = names.iter().map(String::as_str).collect();
    let many = batch(root, 0, &names);
    let mut heavy = batch(
        root,
        0,
        &names[..GRAPH_APPEND_BATCH_BYTES / MAX_STORED_TASK_BYTES + 1],
    );
    for child in &mut heavy.children {
        child.task.input = Bytes::from(vec![0_u8; MAX_STORED_TASK_BYTES]);
    }
    for invalid in [empty, gap, repeated, many, heavy] {
        assert_eq!(
            fixture.store.append_graph_children(invalid).await,
            Err(TaskStoreError::InvalidRecord)
        );
    }
    assert_eq!(emitted(&fixture.store, root).await, (0, 0));
}
