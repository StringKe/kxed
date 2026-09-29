use super::super::SqlTaskStore;
use crate::storage::{StoredTaskType, TaskAdmission, TaskStore};
use crate::{TaskId, TaskStatus};
use bytes::Bytes;
use kxed_core::audit::{Actor, ActorIdKind};
use sea_orm::sea_query::Query;
use sea_orm::{ConnectOptions, ConnectionTrait, Database, DbBackend};
use std::time::Duration;

#[tokio::test]
async fn database_releases_idle_transaction_locks_without_client_cleanup() {
    let Ok(url) = std::env::var("KXED_TEST_TASK_DATABASE_URL") else {
        eprintln!("SKIP: requires KXED_TEST_TASK_DATABASE_URL for PostgreSQL or MySQL");
        return;
    };
    let mut options = ConnectOptions::new(url);
    options.max_connections(2).sqlx_logging(false);
    let database = Database::connect(options).await.unwrap();
    if database.get_database_backend() == DbBackend::Sqlite {
        eprintln!("SKIP: SQLite cannot terminate a suspended process holding a file lock");
        return;
    }
    SqlTaskStore::migrate(&database, ActorIdKind::BigInt)
        .await
        .unwrap();
    let store = SqlTaskStore::new(
        database.clone(),
        uuid::Uuid::new_v4().to_string(),
        ActorIdKind::BigInt,
    )
    .await
    .unwrap();
    let id = TaskId::from_bytes(*uuid::Uuid::new_v4().as_bytes());
    store
        .admit(TaskAdmission {
            id,
            task_type: StoredTaskType {
                kind: 100,
                identity: "idle_transaction_test".into(),
                version: 1,
            },
            input: Bytes::from_static(b"original"),
            due_unix_millis: 0,
            scheduled: false,
            idempotency: None,
            fingerprint: *blake3::hash(b"original").as_bytes(),
            actor: Actor::system(),
        })
        .await
        .unwrap();
    let transaction = store.begin_transaction().await.unwrap();
    let statement = Query::update()
        .table(super::super::TABLE)
        .value("input", b"uncommitted".to_vec())
        .cond_where(store.by_id(id))
        .to_owned();
    transaction.execute(&statement).await.unwrap();
    tokio::time::sleep(Duration::from_millis(5_500)).await;
    assert_eq!(
        tokio::time::timeout(
            Duration::from_secs(2),
            store.cancel(id, Bytes::new(), Duration::from_secs(1), Actor::system())
        )
        .await
        .unwrap()
        .unwrap(),
        Some(TaskStatus::Cancelled)
    );
    assert_eq!(
        store.get(id).await.unwrap().unwrap().admission.input,
        Bytes::from_static(b"original")
    );
    assert!(transaction.commit().await.is_err());
    let cleanup = Query::delete()
        .from_table(super::super::TABLE)
        .cond_where(store.by_id(id))
        .to_owned();
    database.execute(&cleanup).await.unwrap();
    database.close().await.unwrap();
}
