use super::support::admission;
use kxed_runtime::task::storage::{SqlTaskStore, SqlTaskStoreConfig, TaskStore, TaskStoreError};
use sea_orm::sea_query::{Expr, ExprTrait, Query};
use sea_orm::{ConnectionTrait, DbBackend, Statement};
use std::time::Duration;

#[tokio::test]
#[ignore = "requires KXED_TEST_TASK_DATABASE_URL for PostgreSQL, MySQL or TiDB"]
async fn concurrent_startups_restore_missing_indexes_under_each_prefix() {
    use crate::support::{TemporaryDatabase, connect};

    let url = std::env::var("KXED_TEST_TASK_DATABASE_URL").unwrap();
    let admin = connect(&url).await;
    let temp = TemporaryDatabase::database(&admin, &url, "kxed_repair").await;
    admin.close().await.unwrap();
    let database = connect(&temp.url).await;
    let backend = database.get_database_backend();
    for prefix in ["kxed", "Tenant_B"] {
        let config = SqlTaskStoreConfig::default()
            .with_url(temp.url.clone())
            .with_table_prefix(prefix)
            .unwrap();
        let store = SqlTaskStore::connect(&config)
            .await
            .unwrap_or_else(|err| panic!("{prefix}: {err:?}"));
        assert_eq!(store.tables(), &config.tables);
        let task = admission();
        assert_eq!(store.admit(task.clone()).await.unwrap(), task.id);
        store.close().await.unwrap();
        SqlTaskStore::migrate_with_tables(&database, config.actor_id, &config.tables)
            .await
            .unwrap();
        let physical = if backend == DbBackend::Postgres {
            prefix.to_ascii_lowercase()
        } else {
            prefix.to_owned()
        };
        for (table, suffix) in [("task_records", "lease"), ("cron_schedules", "declared")] {
            let table = format!("{physical}_{table}");
            let name = format!("{table}_{suffix}");
            let (drop_index, lookup) = match backend {
                DbBackend::Postgres => (
                    format!("DROP INDEX {name}"),
                    format!(
                        "SELECT 1 FROM pg_indexes WHERE tablename = '{table}' AND indexname = '{name}'"
                    ),
                ),
                DbBackend::MySql => (
                    format!("DROP INDEX {name} ON {table}"),
                    format!(
                        "SELECT 1 FROM information_schema.statistics WHERE table_schema = DATABASE() AND table_name = '{table}' AND index_name = '{name}'"
                    ),
                ),
                _ => panic!("requires a SQL server"),
            };
            database.execute_unprepared(&drop_index).await.unwrap();
            let probe = || database.query_one_raw(Statement::from_string(backend, lookup.clone()));
            assert!(probe().await.unwrap().is_none(), "{name}");
            let (a, b, c) = tokio::join!(
                SqlTaskStore::connect(&config),
                SqlTaskStore::connect(&config),
                SqlTaskStore::connect(&config)
            );
            for result in [a, b, c] {
                let store = result.unwrap_or_else(|err| panic!("{name}: {err:?}"));
                assert!(probe().await.unwrap().is_some(), "{name}");
                let restored = store.get(task.id).await.unwrap().unwrap();
                assert_eq!(restored.admission.input, task.input);
                store.close().await.unwrap();
            }
        }
    }
    database.close().await.unwrap();
}

#[tokio::test]
async fn sqlite_does_not_count_another_tables_index_or_remove_it() {
    let file = tempfile::NamedTempFile::new().unwrap();
    let database = sea_orm::Database::connect(format!("sqlite://{}", file.path().display()))
        .await
        .unwrap();
    check_index_owner(&database).await;
    database.close().await.unwrap();
}

#[tokio::test]
#[ignore = "requires KXED_TEST_TASK_DATABASE_URL for PostgreSQL, MySQL or TiDB"]
async fn a_same_named_index_on_another_task_table_cannot_mask_a_missing_index() {
    use crate::support::{TemporaryDatabase, connect};

    let url = std::env::var("KXED_TEST_TASK_DATABASE_URL").unwrap();
    let admin = connect(&url).await;
    let temp = TemporaryDatabase::database(&admin, &url, "kxed_owner").await;
    admin.close().await.unwrap();
    let database = connect(&temp.url).await;
    check_index_owner(&database).await;
    database.close().await.unwrap();
}

async fn check_index_owner(database: &sea_orm::DatabaseConnection) {
    let actor = SqlTaskStoreConfig::default().actor_id;
    SqlTaskStore::migrate(database, actor).await.unwrap();
    let mysql = database.get_database_backend() == DbBackend::MySql;
    let drop_index = async |table: &str| {
        let mut sql = String::from("DROP INDEX kxed_task_records_lease");
        if mysql {
            sql.push_str(&format!(" ON {table}"));
        }
        database.execute_unprepared(&sql).await
    };
    drop_index("kxed_task_records").await.unwrap();
    database
        .execute_unprepared(
            "CREATE INDEX kxed_task_records_lease ON kxed_cron_schedules (namespace)",
        )
        .await
        .unwrap();
    let result = SqlTaskStore::migrate(database, actor).await;
    if mysql {
        result.unwrap();
        drop_index("kxed_task_records").await.unwrap();
    } else {
        assert!(
            matches!(result, Err(TaskStoreError::CorruptRecord)),
            "{result:?}"
        );
    }
    drop_index("kxed_cron_schedules").await.unwrap();
    SqlTaskStore::migrate(database, actor).await.unwrap();
    drop_index("kxed_task_records").await.unwrap();
}

const FULL_INDEX_REPLACEMENTS: [&str; 4] = [
    "DROP INDEX kxed_task_records_lease",
    "DROP INDEX kxed_task_records_retention",
    "CREATE INDEX kxed_task_records_lease ON kxed_task_records (namespace, state, lease_until, id)",
    "CREATE INDEX kxed_task_records_retention ON kxed_task_records (namespace, expires, id)",
];

async fn index(database: &sea_orm::DatabaseConnection, name: &str) -> Option<String> {
    database
        .query_one_raw(Statement::from_sql_and_values(
            DbBackend::Sqlite,
            "SELECT sql FROM sqlite_schema WHERE type = 'index' AND name = ?",
            [name.into()],
        ))
        .await
        .unwrap()
        .map(|row| row.try_get::<String>("", "sql").unwrap())
}

async fn lease_index(database: &sea_orm::DatabaseConnection) -> Option<String> {
    index(database, "kxed_task_records_lease").await
}

async fn plan(database: &sea_orm::DatabaseConnection, query: &str) -> String {
    database
        .query_all_raw(Statement::from_string(
            DbBackend::Sqlite,
            format!("EXPLAIN QUERY PLAN {query}"),
        ))
        .await
        .unwrap()
        .into_iter()
        .map(|row| row.try_get::<String>("", "detail").unwrap())
        .collect::<Vec<_>>()
        .join("\n")
}

/// 部分索引 `kxed_task_records_other_format` 仅收录 `format_version <> 1` 的行供启动格式扫描使用，正常领取不命中该索引；缺失索引在连接时自动补建。
#[tokio::test]
async fn only_the_format_scan_uses_the_format_index_and_tables_missing_added_indexes_gain_them() {
    let directory = tempfile::tempdir().unwrap();
    let url = format!(
        "sqlite://{}?mode=rwc",
        directory.path().join("tasks.sqlite").display()
    );
    let config = SqlTaskStoreConfig::default().with_url(url.clone());
    SqlTaskStore::connect(&config)
        .await
        .unwrap()
        .close()
        .await
        .unwrap();
    let database = sea_orm::Database::connect(&url).await.unwrap();
    let created = index(&database, "kxed_task_records_other_format")
        .await
        .expect("new tables carry the format index");
    assert!(created.contains("WHERE format_version <> 1"), "{created}");
    let scan = plan(
        &database,
        "SELECT * FROM kxed_task_records WHERE namespace = 'tasks' AND format_version <> 1 LIMIT 1",
    )
    .await;
    assert!(
        scan.contains("USING INDEX kxed_task_records_other_format"),
        "{scan}"
    );
    let claim = plan(
        &database,
        "SELECT id FROM kxed_task_records WHERE namespace = 'tasks' AND format_version = 1 AND state = 0 AND due_unix_ms <= 1 AND state < 6 ORDER BY due_unix_ms, id LIMIT 64",
    )
    .await;
    assert!(!claim.contains("kxed_task_records_other_format"), "{claim}");

    for statement in [
        "DROP INDEX kxed_task_records_other_format",
        "DROP INDEX kxed_task_records_lease",
    ] {
        database.execute_unprepared(statement).await.unwrap();
    }
    assert!(
        index(&database, "kxed_task_records_other_format")
            .await
            .is_none()
    );
    let store = SqlTaskStore::connect(&config).await.unwrap();
    assert!(
        index(&database, "kxed_task_records_other_format")
            .await
            .is_some()
    );
    assert!(lease_index(&database).await.is_some());
    store.close().await.unwrap();

    database
        .execute_unprepared("DROP INDEX kxed_task_records_other_format")
        .await
        .unwrap();
    let store = SqlTaskStore::connect(&config).await.unwrap();
    assert!(
        index(&database, "kxed_task_records_other_format")
            .await
            .is_some()
    );
    store.close().await.unwrap();
    database.close().await.unwrap();
}

/// 过期租约接管分段按 `(state, lease_until)` 仅扫描持有租约的行；缺租约索引的表在连接时自动补建。
#[tokio::test]
async fn task_tables_index_only_leased_records_and_a_table_missing_that_index_gains_it() {
    let directory = tempfile::tempdir().unwrap();
    let url = format!(
        "sqlite://{}?mode=rwc",
        directory.path().join("tasks.sqlite").display()
    );
    let config = SqlTaskStoreConfig::default().with_url(url.clone());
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
        .execute_unprepared("DROP INDEX kxed_task_records_lease")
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
    let config = SqlTaskStoreConfig::default().with_url(url.clone());
    SqlTaskStore::connect(&config)
        .await
        .unwrap()
        .close()
        .await
        .unwrap();
    let database = sea_orm::Database::connect(&url).await.unwrap();
    for statement in FULL_INDEX_REPLACEMENTS {
        database.execute_unprepared(statement).await.unwrap();
    }

    let store = SqlTaskStore::connect(&config).await.unwrap();
    let lease_sql = index(&database, "kxed_task_records_lease").await.unwrap();
    let retention_sql = index(&database, "kxed_task_records_retention")
        .await
        .unwrap();
    assert!(!lease_sql.contains("WHERE"), "{lease_sql}");
    assert!(!retention_sql.contains("WHERE"), "{retention_sql}");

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
    assert_eq!(store.prune(64, Duration::ZERO).await.unwrap(), 1);
    assert!(store.get(id).await.unwrap().is_none());
    store.close().await.unwrap();
    database.close().await.unwrap();
}
