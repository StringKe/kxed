use super::*;
use bytes::Bytes;
use kxed_runtime::task::TaskStatus;
use kxed_runtime::task::storage::{TaskCheckpoint, TaskStoreError};

#[tokio::test]
async fn checkpoint_and_settlement_record_the_submitter_as_updater() {
    let fixture = DatabaseFixture::new().await;
    let mut task = admission();
    task.actor = user("42");
    fixture.store.admit(task.clone()).await.unwrap();
    let lease = fixture.store.claim(held(1)).await.unwrap()[0]
        .lease
        .unwrap();
    let key = task.id.to_string();
    let progress = TaskCheckpoint {
        input: Bytes::from_static(b"attempt=1"),
        due_unix_ms: 0,
        status: TaskStatus::Running,
        attempt: 1,
        sequence: 1,
    };
    assert!(fixture.store.checkpoint(lease, progress).await.unwrap());
    let written = audit_row(
        &fixture.database,
        &fixture.namespace,
        RECORDS,
        "id",
        key.clone(),
    )
    .await;
    assert_eq!(written.updated_by, by(42, "user"));

    probe(&fixture, RECORDS, "id", key.clone()).await;
    assert!(
        fixture
            .store
            .finish(
                lease,
                TaskStatus::Succeeded,
                "done".into(),
                Duration::from_secs(60)
            )
            .await
            .unwrap()
    );
    let finished = audit_row(&fixture.database, &fixture.namespace, RECORDS, "id", key).await;
    assert_eq!(finished.updated_by, by(42, "user"));
    assert_eq!(finished.created_by, by(42, "user"));
    assert_eq!(finished.deleted_at, None);
}

#[tokio::test]
async fn cancellation_records_the_caller_without_soft_deleting_the_task() {
    let fixture = DatabaseFixture::new().await;
    let mut task = admission();
    task.actor = user("42");
    fixture.store.admit(task.clone()).await.unwrap();
    assert_eq!(
        fixture
            .store
            .cancel(
                task.id,
                "cancelled".into(),
                Duration::from_secs(60),
                admin()
            )
            .await
            .unwrap(),
        Some(TaskStatus::Cancelled)
    );
    let written = audit_row(
        &fixture.database,
        &fixture.namespace,
        RECORDS,
        "id",
        task.id.to_string(),
    )
    .await;
    assert_eq!(written.updated_by, by(9, "admin"));
    assert_eq!(written.created_by, by(42, "user"));
    assert_eq!(written.deleted_at, None);
    assert_eq!(written.deleted_by, (None, None));
    let stored = fixture.store.get(task.id).await.unwrap().unwrap();
    assert_eq!(stored.admission.actor, user("42"));
}

#[tokio::test]
async fn subjects_that_do_not_fit_the_actor_id_kind_are_rejected_before_writing() {
    let fixture = DatabaseFixture::new().await;
    let mut task = admission();
    task.actor = user("alice");
    assert_eq!(
        fixture.store.admit(task.clone()).await,
        Err(TaskStoreError::InvalidRecord)
    );
    assert!(fixture.store.get(task.id).await.unwrap().is_none());

    task.actor = user("42");
    fixture.store.admit(task.clone()).await.unwrap();
    assert_eq!(
        fixture
            .store
            .cancel(
                task.id,
                "cancelled".into(),
                Duration::from_secs(60),
                user("alice")
            )
            .await,
        Err(TaskStoreError::InvalidRecord)
    );
    let stored = fixture.store.get(task.id).await.unwrap().unwrap();
    assert_eq!(stored.status, TaskStatus::Queued);
    let written = audit_row(
        &fixture.database,
        &fixture.namespace,
        RECORDS,
        "id",
        task.id.to_string(),
    )
    .await;
    assert_eq!(written.updated_by, by(42, "user"));
}
