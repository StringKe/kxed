use super::support::{admission, claim, DatabaseFixture};
use bytes::Bytes;
use kxed_task::storage::{TaskCheckpoint, TaskStore, TaskStoreError, MAX_STORED_TASK_BYTES};
use kxed_task::TaskStatus;

#[tokio::test]
async fn checkpoints_preserve_fencing_and_snapshot_reads_match_durable_progress() {
    let fixture = DatabaseFixture::new().await;
    let input = admission();
    fixture.store.admit(input.clone()).await.unwrap();
    let record = fixture.store.claim(claim(1)).await.unwrap().pop().unwrap();
    let lease = record.lease.unwrap();
    let progress = TaskCheckpoint {
        input: Bytes::from_static(b"attempt=1"),
        due_unix_millis: i64::MAX,
        status: TaskStatus::Scheduled,
        attempt: 1,
        sequence: 1,
    };
    assert!(fixture
        .store
        .checkpoint(lease, progress.clone())
        .await
        .unwrap());
    assert!(fixture
        .store
        .checkpoint(lease, progress.clone())
        .await
        .unwrap());
    let snapshot = fixture
        .store
        .inspect(input.id)
        .await
        .unwrap()
        .found()
        .unwrap();
    assert_eq!(snapshot.status, TaskStatus::Scheduled);
    assert_eq!(snapshot.lease, Some(lease));
    let saved = fixture.store.get(input.id).await.unwrap().unwrap();
    assert_eq!(saved.admission.input, progress.input);
    assert_eq!(saved.admission.fingerprint, input.fingerprint);
    assert_eq!(saved.admission.due_unix_millis, i64::MAX);
    assert!(fixture.store.release(lease).await.unwrap());
    let released = fixture
        .store
        .inspect(input.id)
        .await
        .unwrap()
        .found()
        .unwrap();
    assert_eq!(released.status, TaskStatus::Scheduled);
    assert!(fixture.store.claim(claim(2)).await.unwrap().is_empty());
    assert!(!fixture.store.checkpoint(lease, progress).await.unwrap());
}

#[tokio::test]
async fn invalid_and_cancelled_checkpoints_cannot_change_saved_input() {
    let fixture = DatabaseFixture::new().await;
    let input = admission();
    fixture.store.admit(input.clone()).await.unwrap();
    let lease = fixture.store.claim(claim(1)).await.unwrap()[0]
        .lease
        .unwrap();
    for progress in [
        TaskCheckpoint {
            input: Bytes::new(),
            due_unix_millis: 0,
            status: TaskStatus::Succeeded,
            attempt: 0,
            sequence: 0,
        },
        TaskCheckpoint {
            input: Bytes::from(vec![0; MAX_STORED_TASK_BYTES + 1]),
            due_unix_millis: 0,
            status: TaskStatus::Running,
            attempt: 0,
            sequence: 0,
        },
    ] {
        assert_eq!(
            fixture.store.checkpoint(lease, progress).await,
            Err(TaskStoreError::InvalidRecord)
        );
    }
    fixture
        .store
        .cancel(
            input.id,
            Bytes::from_static(b"cancel"),
            std::time::Duration::from_secs(5),
            kxed_core::audit::Actor::system(),
        )
        .await
        .unwrap();
    assert!(!fixture
        .store
        .checkpoint(
            lease,
            TaskCheckpoint {
                input: Bytes::new(),
                due_unix_millis: 0,
                status: TaskStatus::Running,
                attempt: 0,
                sequence: 0,
            }
        )
        .await
        .unwrap());
    let saved = fixture.store.get(input.id).await.unwrap().unwrap();
    assert_eq!(saved.admission.input, input.input);
    assert_eq!(saved.status, TaskStatus::Cancelled);
}
