use super::{DatabaseFixture, child, child_claim, definition, root};
use kxed_runtime::task::storage::{GraphStore, TaskStore};
use kxed_runtime::task::{TaskMode, TaskStatus};
use std::time::Duration;

#[tokio::test]
async fn independent_workers_share_one_graph_concurrency_budget() {
    let fixture = DatabaseFixture::new().await;
    let mut limited = definition(TaskMode::Map);
    limited.max_in_flight = 1;
    let root = root(&fixture, limited).await;
    for ordinal in 0..3 {
        fixture
            .store
            .append_graph_child(child(root, ordinal, &ordinal.to_string()))
            .await
            .unwrap();
    }
    let other = fixture.reconnect().await;
    for _ in 0..3 {
        let (left, right) = tokio::join!(
            fixture.store.claim(child_claim(2)),
            other.claim(child_claim(3))
        );
        let claimed = left
            .unwrap()
            .into_iter()
            .chain(right.unwrap())
            .collect::<Vec<_>>();
        assert_eq!(claimed.len(), 1);
        fixture
            .store
            .finish(
                claimed[0].lease.unwrap(),
                TaskStatus::Succeeded,
                "done".into(),
                Duration::from_secs(10),
            )
            .await
            .unwrap();
    }
    assert_eq!(
        fixture
            .store
            .graph_progress(root)
            .await
            .unwrap()
            .unwrap()
            .terminal_children,
        3
    );
}

#[tokio::test]
async fn a_slow_first_child_bounds_how_far_later_children_can_run() {
    let fixture = DatabaseFixture::new().await;
    let root = root(&fixture, definition(TaskMode::Map)).await;
    let requests = (0..3)
        .map(|ordinal| child(root, ordinal, &ordinal.to_string()))
        .collect::<Vec<_>>();
    for request in &requests {
        fixture
            .store
            .append_graph_child(request.clone())
            .await
            .unwrap();
    }
    let claimed = fixture.store.claim(child_claim(2)).await.unwrap();
    assert_eq!(claimed.len(), 2);
    let first = claimed
        .iter()
        .find(|record| record.admission.id == requests[0].task.id)
        .unwrap();
    let second = claimed
        .iter()
        .find(|record| record.admission.id == requests[1].task.id)
        .unwrap();
    fixture
        .store
        .finish(
            second.lease.unwrap(),
            TaskStatus::Succeeded,
            "second".into(),
            Duration::from_secs(10),
        )
        .await
        .unwrap();
    assert!(
        fixture
            .reconnect()
            .await
            .claim(child_claim(3))
            .await
            .unwrap()
            .is_empty()
    );
    fixture
        .store
        .finish(
            first.lease.unwrap(),
            TaskStatus::Succeeded,
            "first".into(),
            Duration::from_secs(10),
        )
        .await
        .unwrap();
    let next = fixture.store.claim(child_claim(3)).await.unwrap();
    assert_eq!(next.len(), 1);
    assert_eq!(next[0].admission.id, requests[2].task.id);
}
