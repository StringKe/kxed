use super::catalog;
use crate::task::storage::sql::driver;
use crate::task::storage::sql::TaskTables;
use crate::task::storage::TaskStoreError;
use kxed_core::audit::ActorIdKind;
use sea_orm::{ConnectOptions, ConnectionTrait, Database, DbBackend, Statement};

const KIND: ActorIdKind = ActorIdKind::BigInt;

#[test]
fn the_format_index_predicate_excludes_exactly_the_current_format() {
    assert_eq!(
        super::OTHER_FORMAT,
        format!("format_version <> {}", crate::task::storage::sql::FORMAT)
    );
}

#[tokio::test]
async fn custom_prefix_initializes_tables_and_derived_indexes_without_default_tables() {
    let directory = tempfile::tempdir().unwrap();
    let url = format!(
        "sqlite://{}?mode=rwc",
        directory.path().join("tasks.sqlite").display()
    );
    let mut options = ConnectOptions::new(url);
    options.max_connections(1).sqlx_logging(false);
    let database = Database::connect(options).await.unwrap();
    let driver = driver::of(DbBackend::Sqlite, 1).unwrap();
    let tables = TaskTables::with_prefix("acme").unwrap();

    super::initialize(&database, driver.as_ref(), KIND, &tables)
        .await
        .unwrap();
    assert!(
        catalog::is_complete(&database, driver.as_ref(), KIND, &tables)
            .await
            .unwrap()
    );

    let default_tables = TaskTables::default();
    assert!(
        !catalog::is_complete(&database, driver.as_ref(), KIND, &default_tables)
            .await
            .unwrap()
    );

    // 同一库内同时初始化不同前缀不会产生表名或索引名冲突。
    let other = TaskTables::with_prefix("beta").unwrap();
    super::initialize(&database, driver.as_ref(), KIND, &other)
        .await
        .unwrap();
    assert!(
        catalog::is_complete(&database, driver.as_ref(), KIND, &other)
            .await
            .unwrap()
    );

    // 已有表的审计列类型不符时直接返回 SchemaMismatch。
    let mismatch = super::initialize(&database, driver.as_ref(), ActorIdKind::Uuid, &tables).await;
    assert_eq!(mismatch, Err(TaskStoreError::SchemaMismatch));

    let rows = database
        .query_all_raw(Statement::from_string(
            DbBackend::Sqlite,
            "SELECT name FROM sqlite_schema WHERE type = 'table' AND name LIKE 'kxed_%'",
        ))
        .await
        .unwrap();
    assert!(rows.is_empty(), "default kxed_* tables must not be created");
}
