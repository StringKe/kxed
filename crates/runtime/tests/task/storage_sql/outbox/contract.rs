use super::super::support::{admission, connect, DatabaseFixture};
use super::{outbox, probe};
use kxed_core::audit::ActorIdKind;
use kxed_runtime::task::storage::{BeginWrite, SqlTaskStore, TaskStore, TaskStoreError};
use kxed_runtime::task::TaskSubmitError;
use sea_orm::{ConnectionTrait, TransactionTrait};

#[tokio::test]
async fn a_within_key_conflict_preserves_the_callers_transaction_and_namespace() {
    let fixture = DatabaseFixture::new().await;
    let host = outbox(&fixture).await;
    let transaction = fixture.database.begin_write().await.unwrap();
    let first = host
        .service
        .submit(probe())
        .max_result(128)
        .key("within-conflict")
        .within(&transaction)
        .await
        .unwrap();
    let mut changed = probe();
    changed.failures = 1;
    let conflict = host
        .service
        .submit(changed)
        .max_result(128)
        .key("within-conflict")
        .within(&transaction)
        .await;
    assert!(matches!(
        conflict,
        Err(TaskSubmitError::IdempotencyConflict)
    ));
    let again = host
        .service
        .submit(probe())
        .max_result(128)
        .key("within-conflict")
        .within(&transaction)
        .await
        .unwrap();
    assert_eq!(first.id(), again.id());
    transaction.commit().await.unwrap();
    assert!(fixture.store.get(first.id()).await.unwrap().is_some());
    let other = SqlTaskStore::new(
        connect(&fixture.url).await,
        uuid::Uuid::new_v4().to_string(),
        ActorIdKind::BigInt,
    )
    .await
    .unwrap();
    assert!(other.get(first.id()).await.unwrap().is_none());
    other.close().await.unwrap();
    host.service.shutdown().await.unwrap();
}

// deferred 事务先读后写会遇到 BUSY_SNAPSHOT；该语句失败并未决定调用方事务的提交结果。
#[tokio::test]
async fn sqlite_a_within_write_lock_failure_is_unavailable_instead_of_commit_unknown() {
    let directory = tempfile::tempdir().unwrap();
    let url = format!(
        "sqlite://{}?mode=rwc",
        directory.path().join("busy.sqlite").display()
    );
    let fixture = DatabaseFixture::at(url, directory).await;
    let business = connect(&fixture.url).await;
    let transaction = business.begin().await.unwrap();
    transaction
        .execute_unprepared("SELECT COUNT(*) FROM kxed_task_records")
        .await
        .unwrap();
    let witness = fixture.store.admit(admission()).await.unwrap();
    let task = admission();
    let id = task.id;
    assert_eq!(
        fixture.store.admit_within(&transaction, task).await,
        Err(TaskStoreError::Unavailable)
    );
    transaction.rollback().await.unwrap();
    assert!(fixture.store.get(id).await.unwrap().is_none());
    assert!(fixture.store.get(witness).await.unwrap().is_some());
}
