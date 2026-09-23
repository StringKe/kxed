use super::{child, child_claim, definition, root, DatabaseFixture};
use kxed_task::storage::{GraphStore, TaskStore};
use kxed_task::{TaskId, TaskMode, TaskStatus};
use std::time::Duration;

#[tokio::test]
async fn a_ready_graph_batch_is_claimed_within_the_default_control_deadline() {
    let fixture = DatabaseFixture::new().await;
    let mut definition = definition(TaskMode::Map);
    definition.max_children = 32;
    definition.max_bytes = 65_536;
    definition.max_in_flight = 8;
    definition.reorder_window = 32;
    for _ in 0..16 {
        let root = root(&fixture, definition.clone()).await;
        assert!(fixture
            .store
            .renew(root, Duration::from_secs(60))
            .await
            .unwrap());
        for ordinal in 0..32 {
            fixture
                .store
                .append_graph_child(child(root, ordinal, &ordinal.to_string()))
                .await
                .unwrap();
        }
    }
    let mut request = child_claim(2);
    request.limit = 8;
    let records = tokio::time::timeout(
        kxed_task::TaskSettings::default().control_deadline,
        fixture.store.claim(request),
    )
    .await
    .expect("ready graph claims exceeded the public control deadline")
    .unwrap();
    assert_eq!(records.len(), 8);
    let ids: std::collections::BTreeSet<_> =
        records.iter().map(|record| record.admission.id).collect();
    assert_eq!(ids.len(), 8);
    assert!(records.iter().all(|record| record.lease.is_some()));
}

#[tokio::test]
async fn claim_limit_applies_after_graph_window_and_capacity_filters() {
    let fixture = DatabaseFixture::new().await;
    let mut definition = definition(TaskMode::Map);
    definition.max_in_flight = 1;
    definition.reorder_window = 1;
    let root = root(&fixture, definition.clone()).await;
    let mut first = child(root, 0, "first");
    first.task.id = TaskId::from_bytes([10; 16]);
    let mut second = child(root, 1, "second");
    second.task.id = TaskId::from_bytes([1; 16]);
    for task in [first.clone(), second.clone()] {
        fixture.store.append_graph_child(task).await.unwrap();
    }
    let mut request = child_claim(2);
    request.limit = 1;
    let claimed = fixture.store.claim(request.clone()).await.unwrap();
    assert_eq!(claimed.len(), 1);
    assert_eq!(claimed[0].admission.id, first.task.id);
    let mut unrelated = super::super::support::admission();
    unrelated.task_type = definition.child_type;
    unrelated.id = TaskId::from_bytes([20; 16]);
    fixture.store.admit(unrelated.clone()).await.unwrap();
    let available = fixture.store.claim(request.clone()).await.unwrap();
    assert_eq!(available.len(), 1);
    assert_eq!(available[0].admission.id, unrelated.id);
    fixture
        .store
        .finish(
            claimed[0].lease.unwrap(),
            TaskStatus::Succeeded,
            "result".into(),
            Duration::from_secs(60),
        )
        .await
        .unwrap();
    let next = fixture.store.claim(request).await.unwrap();
    assert_eq!(next.len(), 1);
    assert_eq!(next[0].admission.id, second.task.id);
}
