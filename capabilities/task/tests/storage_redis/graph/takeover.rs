use super::*;
use bytes::Bytes;
use kxed_task::storage::TaskCheckpoint;

#[tokio::test]
#[ignore = "requires KXED_TEST_TASK_REDIS_URL"]
async fn a_released_graph_root_is_queued_and_returns_to_its_phase_on_reopen() {
    let fixture = Fixture::new().await;
    let root = root(&fixture).await;
    fixture
        .store
        .append_graph_child(child(root, 0))
        .await
        .unwrap();
    fixture.store.seal_graph(root, 1).await.unwrap();
    fixture
        .store
        .checkpoint_graph_map(GraphMapCheckpoint {
            root,
            emitted: 1,
            mapper_state: Some("mapper-state".into()),
        })
        .await
        .unwrap();
    let status = || async { fixture.store.get(root.id).await.unwrap().unwrap().status };
    assert!(fixture.store.release(root).await.unwrap());
    assert_eq!(status().await, TaskStatus::Queued);
    let claimed = fixture.store.claim(claim(2)).await.unwrap().pop().unwrap();
    fixture
        .store
        .open_graph(claimed.lease.unwrap(), definition())
        .await
        .unwrap()
        .unwrap();
    assert_eq!(status().await, TaskStatus::WaitingChildren);
    fixture.close().await;
}

#[tokio::test]
#[ignore = "requires KXED_TEST_TASK_REDIS_URL"]
async fn a_reopened_graph_root_returns_from_running_to_its_phase() {
    let fixture = Fixture::new().await;
    let root = root(&fixture).await;
    let running = TaskCheckpoint {
        input: Bytes::from_static(b"input"),
        due_unix_millis: 0,
        status: TaskStatus::Running,
    };
    assert!(fixture.store.checkpoint(root, running).await.unwrap());
    fixture
        .store
        .open_graph(root, definition())
        .await
        .unwrap()
        .unwrap();
    let stored = fixture.store.get(root.id).await.unwrap().unwrap();
    assert_eq!(stored.status, TaskStatus::Mapping);
    fixture.close().await;
}

#[tokio::test]
#[ignore = "requires KXED_TEST_TASK_REDIS_URL"]
async fn releasing_a_task_waiting_for_retry_keeps_it_scheduled() {
    let fixture = Fixture::new().await;
    let task = admission();
    fixture.store.admit(task.clone()).await.unwrap();
    let lease = fixture.store.claim(claim(1)).await.unwrap()[0]
        .lease
        .unwrap();
    let retry = TaskCheckpoint {
        input: Bytes::from_static(b"attempt=1"),
        due_unix_millis: i64::MAX,
        status: TaskStatus::Scheduled,
    };
    assert!(fixture.store.checkpoint(lease, retry).await.unwrap());
    assert!(fixture.store.release(lease).await.unwrap());
    let released = fixture.store.inspect(task.id).await.unwrap().unwrap();
    assert_eq!(released.status, TaskStatus::Scheduled);
    assert!(fixture.store.claim(claim(2)).await.unwrap().is_empty());
    fixture.close().await;
}
