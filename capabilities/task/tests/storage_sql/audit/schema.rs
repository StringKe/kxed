use super::cron::schedule;
use super::{audit_row, by, user, Isolated, RECORDS};
use crate::support::admission;
use kxed_core::audit::{Actor, ActorIdKind, AUDIT_COLUMNS};
use kxed_task::storage::{CronStore, SqlTaskStore, TaskStore, TaskStoreError};
use sea_orm::ConnectionTrait;

const AUDITED: [&str; 5] = [
    "kxed_task_records",
    "kxed_cron_schedules",
    "kxed_cron_occurrences",
    "kxed_task_graphs",
    "kxed_task_graph_children",
];

#[tokio::test]
async fn legacy_tables_gain_audit_columns_and_existing_rows_read_back_as_system() {
    let isolated = Isolated::new().await;
    let database = &isolated.database;
    SqlTaskStore::migrate(database, ActorIdKind::BigInt)
        .await
        .unwrap();
    let store = SqlTaskStore::new(database.clone(), "legacy", ActorIdKind::BigInt)
        .await
        .unwrap();
    let mut task = admission();
    task.actor = user("42");
    store.admit(task.clone()).await.unwrap();
    let cron = schedule(user("5"));
    store.register_cron(cron.clone()).await.unwrap();
    for table in AUDITED {
        for column in AUDIT_COLUMNS {
            database
                .execute_unprepared(&format!("ALTER TABLE {table} DROP COLUMN {column}"))
                .await
                .unwrap();
        }
    }

    SqlTaskStore::migrate(database, ActorIdKind::BigInt)
        .await
        .unwrap();
    let backfilled = audit_row(database, "legacy", RECORDS, "id", task.id.to_string()).await;
    assert_eq!(backfilled.created_by, by(0, ""));
    assert_eq!(backfilled.updated_by, by(0, ""));
    assert!(!backfilled.created_at.is_empty());
    assert_eq!(backfilled.created_at, backfilled.updated_at);
    assert_eq!(backfilled.deleted_at, None);
    assert_eq!(backfilled.deleted_by, (None, None));
    let stored = store.get(task.id).await.unwrap().unwrap();
    assert_eq!(stored.admission.actor, Actor::system());
    let stored = store.get_cron(cron.id).await.unwrap().unwrap();
    assert_eq!(stored.admission.actor, Actor::system());

    let mut fresh = admission();
    fresh.actor = user("43");
    store.admit(fresh.clone()).await.unwrap();
    let stored = store.get(fresh.id).await.unwrap().unwrap();
    assert_eq!(stored.admission.actor, user("43"));
    SqlTaskStore::migrate(database, ActorIdKind::BigInt)
        .await
        .unwrap();
    isolated.close().await;
}

#[tokio::test]
async fn audit_columns_of_another_actor_id_kind_fail_closed_without_ddl() {
    let isolated = Isolated::new().await;
    let database = &isolated.database;
    SqlTaskStore::migrate(database, ActorIdKind::BigInt)
        .await
        .unwrap();
    database
        .execute_unprepared("ALTER TABLE kxed_task_graph_children DROP COLUMN deleted_by_type")
        .await
        .unwrap();
    for kind in [ActorIdKind::Uuid, ActorIdKind::Varchar(64)] {
        assert_eq!(
            SqlTaskStore::migrate(database, kind).await,
            Err(TaskStoreError::SchemaMismatch),
            "{kind:?}"
        );
    }
    let probe = "SELECT deleted_by_type FROM kxed_task_graph_children";
    assert!(database.execute_unprepared(probe).await.is_err());

    SqlTaskStore::migrate(database, ActorIdKind::BigInt)
        .await
        .unwrap();
    database.execute_unprepared(probe).await.unwrap();
    isolated.close().await;
}
