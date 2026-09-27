use super::support::admission;
use kxed_task::storage::{SqlTaskStore, SqlTaskStoreConfig, TaskStore, TaskStoreError};
use sea_orm::sea_query::{Expr, ExprTrait, Query};
use sea_orm::{ConnectionTrait, DbBackend, Statement};
use std::time::Duration;

const WIDE_TASK_TABLE: [&str; 5] = [
    "DROP TABLE kxed_task_records",
    "CREATE TABLE kxed_task_records (namespace VARCHAR(128) NOT NULL, id VARCHAR(32) NOT NULL, incarnation VARCHAR(32) NOT NULL, format_version BIGINT NOT NULL, kind BIGINT NOT NULL, identity VARCHAR(512) NOT NULL, version BIGINT NOT NULL, input BLOB NOT NULL, due_unix_millis BIGINT NOT NULL, scheduled BIGINT NOT NULL, state BIGINT NOT NULL, idempotency VARCHAR(64), fingerprint VARCHAR(64) NOT NULL, generation BIGINT NOT NULL, owner VARCHAR(32), lease_until BIGINT NOT NULL, result BLOB, expires BIGINT NOT NULL, PRIMARY KEY (namespace, id), UNIQUE (namespace, idempotency))",
    "CREATE INDEX kxed_task_due ON kxed_task_records (namespace, state, due_unix_millis, id)",
    "CREATE INDEX kxed_task_lease ON kxed_task_records (namespace, state, lease_until, id)",
    "CREATE INDEX kxed_task_expiry ON kxed_task_records (namespace, state, expires, id)",
];

async fn lease_index(database: &sea_orm::DatabaseConnection) -> Option<String> {
    database
        .query_one_raw(Statement::from_string(
            DbBackend::Sqlite,
            "SELECT sql FROM sqlite_schema WHERE type = 'index' AND name = 'kxed_task_lease'",
        ))
        .await
        .unwrap()
        .map(|row| row.try_get::<String>("", "sql").unwrap())
}

/// 过期租约的接管分段按 (state, lease_until) 只读过期的行；早先建出的缺租约索引的表在连接时补建。
#[tokio::test]
async fn task_tables_index_only_leased_records_and_a_table_missing_that_index_gains_it() {
    let directory = tempfile::tempdir().unwrap();
    let url = format!(
        "sqlite://{}?mode=rwc",
        directory.path().join("tasks.sqlite").display()
    );
    let config = SqlTaskStoreConfig {
        url: url.clone().into(),
        ..Default::default()
    };
    SqlTaskStore::connect(&config)
        .await
        .unwrap()
        .close()
        .await
        .unwrap();
    let database = sea_orm::Database::connect(&url).await.unwrap();
    let created = lease_index(&database)
        .await
        .expect("new tables carry the lease index");
    assert!(created.contains("lease_until > 0"), "{created}");
    database
        .execute_unprepared("DROP INDEX kxed_task_lease")
        .await
        .unwrap();
    assert!(lease_index(&database).await.is_none());

    let store = SqlTaskStore::connect(&config).await.unwrap();
    assert!(lease_index(&database).await.is_some());
    let task = admission();
    store.admit(task.clone()).await.unwrap();
    let mut first = super::support::claim(1);
    first.lease_for = Duration::from_millis(50);
    assert_eq!(store.claim(first).await.unwrap().len(), 1);
    tokio::time::sleep(Duration::from_millis(100)).await;
    let reclaimed = store.claim(super::support::claim(2)).await.unwrap();
    assert_eq!(
        reclaimed
            .iter()
            .map(|record| record.admission.id)
            .collect::<Vec<_>>(),
        [task.id]
    );
    store.close().await.unwrap();
    database.close().await.unwrap();
}

#[tokio::test]
async fn a_table_with_full_lease_and_expiry_indexes_is_served_without_index_ddl() {
    let directory = tempfile::tempdir().unwrap();
    let url = format!(
        "sqlite://{}?mode=rwc",
        directory.path().join("tasks.sqlite").display()
    );
    let config = SqlTaskStoreConfig {
        url: url.clone().into(),
        ..Default::default()
    };
    SqlTaskStore::connect(&config)
        .await
        .unwrap()
        .close()
        .await
        .unwrap();
    let database = sea_orm::Database::connect(&url).await.unwrap();
    for statement in WIDE_TASK_TABLE {
        database.execute_unprepared(statement).await.unwrap();
    }

    let store = SqlTaskStore::connect(&config).await.unwrap();
    let indexes = database
        .query_all_raw(Statement::from_string(
            DbBackend::Sqlite,
            "SELECT name FROM sqlite_schema WHERE type = 'index' AND tbl_name = 'kxed_task_records' AND name LIKE 'kxed_%' ORDER BY name",
        ))
        .await
        .unwrap()
        .into_iter()
        .map(|row| row.try_get::<String>("", "name").unwrap())
        .collect::<Vec<_>>();
    assert_eq!(
        indexes,
        ["kxed_task_due", "kxed_task_expiry", "kxed_task_lease"]
    );

    let mut first = admission();
    first.idempotency = Some([7; 32]);
    let id = store.admit(first.clone()).await.unwrap();
    let mut replay = admission();
    replay.idempotency = first.idempotency;
    replay.fingerprint = first.fingerprint;
    assert_eq!(store.admit(replay.clone()).await.unwrap(), id);
    replay.fingerprint = [8; 32];
    assert_eq!(
        store.admit(replay).await,
        Err(TaskStoreError::IdempotencyConflict)
    );

    store
        .cancel(
            id,
            "cancelled".into(),
            Duration::from_secs(60),
            kxed_core::audit::Actor::system(),
        )
        .await
        .unwrap();
    let expired = Query::update()
        .table("kxed_task_records")
        .value("expires", 1_i64)
        .and_where(Expr::col("id").eq(id.to_string()))
        .to_owned();
    database.execute(&expired).await.unwrap();
    assert_eq!(store.prune(64).await.unwrap(), 1);
    assert!(store.get(id).await.unwrap().is_none());
    store.close().await.unwrap();
    database.close().await.unwrap();
}
