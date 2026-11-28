use super::{catalog, columns, DEAD_INDEX};
use crate::task::storage::sql::claim::{ClaimCandidate, WindowKey};
use crate::task::storage::sql::cron::schema::DECLARED_INDEX;
use crate::task::storage::sql::driver::{self, Dialect, Driver};
use crate::task::storage::sql::{SqlTaskStore, TABLE};
use crate::task::storage::TaskStoreError;
use crate::task::TaskFuture;
use kxed_core::audit::ActorIdKind;
use sea_orm::sea_query::{Cond, SelectStatement};
use sea_orm::{
    ConnectOptions, ConnectionTrait, Database, DatabaseConnection, DatabaseTransaction, DbBackend,
    Statement,
};
use std::sync::Arc;

const KIND: ActorIdKind = ActorIdKind::BigInt;

/// 构造缺少部分列或索引的测试库；单连接池确保连接级 PRAGMA 作用于后续每条语句。
struct IncompleteSchema {
    database: DatabaseConnection,
    driver: Arc<dyn Driver>,
    _directory: tempfile::TempDir,
}

impl IncompleteSchema {
    async fn new() -> Self {
        let directory = tempfile::tempdir().unwrap();
        let url = format!(
            "sqlite://{}?mode=rwc",
            directory.path().join("tasks.sqlite").display()
        );
        let mut options = ConnectOptions::new(url);
        options.max_connections(1).sqlx_logging(false);
        let database = Database::connect(options).await.unwrap();
        let driver = driver::of(DbBackend::Sqlite, 1).unwrap();
        super::initialize(&database, driver.as_ref(), KIND)
            .await
            .unwrap();
        database
            .execute_unprepared(&format!("ALTER TABLE {TABLE} DROP COLUMN deleted_by_type"))
            .await
            .unwrap();
        let schema = Self {
            database,
            driver,
            _directory: directory,
        };
        assert_eq!(schema.missing().await, [(TABLE, "deleted_by_type")]);
        schema
    }

    async fn missing(&self) -> Vec<(&'static str, &'static str)> {
        catalog::inspect(&self.database, self.driver.as_ref(), KIND)
            .await
            .unwrap()
            .missing
    }
}

/// SQLite 驱动只换上迁移锁，确定性地走到 PostgreSQL 在锁内补列的分支。
struct Locked(Arc<dyn Driver>);

impl Driver for Locked {
    fn dialect(&self) -> &'static Dialect {
        self.0.dialect()
    }

    fn limited(&self, query: &SelectStatement, limit: u64) -> Statement {
        self.0.limited(query, limit)
    }

    fn catalog(&self, tables: &str, indexes: &str) -> String {
        self.0.catalog(tables, indexes)
    }

    fn columns(&self, tables: &[&str], columns: &[&str]) -> String {
        self.0.columns(tables, columns)
    }

    fn migration_lock(&self) -> Option<&'static str> {
        Some("SELECT 1")
    }

    fn candidates<'a>(
        &'a self,
        store: &'a SqlTaskStore,
        transaction: &'a DatabaseTransaction,
        eligible: Cond,
        keys: &'a [WindowKey],
        limit: usize,
    ) -> TaskFuture<'a, Result<Vec<ClaimCandidate>, TaskStoreError>> {
        self.0.candidates(store, transaction, eligible, keys, limit)
    }
}

/// 前两次补建索引像 TiDB 那样报重复而目录里还没有，之后对方作业取消，自己的语句才建成。
struct Racing {
    inner: Arc<dyn Driver>,
    rejected: std::sync::atomic::AtomicUsize,
}

impl Driver for Racing {
    fn dialect(&self) -> &'static Dialect {
        self.inner.dialect()
    }

    fn limited(&self, query: &SelectStatement, limit: u64) -> Statement {
        self.inner.limited(query, limit)
    }

    fn catalog(&self, tables: &str, indexes: &str) -> String {
        self.inner.catalog(tables, indexes)
    }

    fn columns(&self, tables: &[&str], columns: &[&str]) -> String {
        self.inner.columns(tables, columns)
    }

    fn add_index(&self, table: &str, index: &driver::Index) -> String {
        if self
            .rejected
            .fetch_add(1, std::sync::atomic::Ordering::SeqCst)
            < 2
        {
            return "CREATE INDEX kxed_racing ON kxed_no_such_table (id)".to_owned();
        }
        self.inner.add_index(table, index)
    }

    fn duplicate_object(&self, _error: &sea_orm::DbErr) -> bool {
        true
    }

    fn candidates<'a>(
        &'a self,
        store: &'a SqlTaskStore,
        transaction: &'a DatabaseTransaction,
        eligible: Cond,
        keys: &'a [WindowKey],
        limit: usize,
    ) -> TaskFuture<'a, Result<Vec<ClaimCandidate>, TaskStoreError>> {
        self.inner
            .candidates(store, transaction, eligible, keys, limit)
    }
}

#[tokio::test]
async fn a_duplicate_index_not_yet_in_the_catalog_is_retried_until_it_is_built() {
    let schema = IncompleteSchema::new().await;
    schema
        .database
        .execute_unprepared(&format!("DROP INDEX {}", DEAD_INDEX.name))
        .await
        .unwrap();
    let racing = Racing {
        inner: schema.driver.clone(),
        rejected: Default::default(),
    };
    assert_eq!(
        super::add_index(&schema.database, &racing, KIND, TABLE, &DEAD_INDEX).await,
        Ok(())
    );
    assert_eq!(racing.rejected.into_inner(), 3);
    let catalog = catalog::inspect(&schema.database, schema.driver.as_ref(), KIND)
        .await
        .unwrap();
    assert!(!catalog.lacks(&DEAD_INDEX));
}

#[test]
fn the_format_index_predicate_excludes_exactly_the_current_format() {
    assert_eq!(
        super::OTHER_FORMAT,
        format!("format_version <> {}", crate::task::storage::sql::FORMAT)
    );
}

#[tokio::test]
async fn a_column_another_process_added_first_is_skipped_and_the_rest_are_added() {
    let schema = IncompleteSchema::new().await;
    let missing = [(TABLE, "created_by_type"), (TABLE, "deleted_by_type")];
    assert_eq!(
        columns::add(&schema.database, schema.driver.as_ref(), KIND, &missing).await,
        Ok(())
    );
    assert!(schema.missing().await.is_empty());
}

#[tokio::test]
async fn an_alter_that_fails_while_the_column_is_still_missing_returns_unavailable() {
    let schema = IncompleteSchema::new().await;
    // query_only 拒绝 ALTER 但放行目录查询，复查时这一列仍然缺失。
    schema
        .database
        .execute_unprepared("PRAGMA query_only = ON")
        .await
        .unwrap();
    let missing = [(TABLE, "deleted_by_type")];
    assert_eq!(
        columns::add(&schema.database, schema.driver.as_ref(), KIND, &missing).await,
        Err(TaskStoreError::Unavailable)
    );
    assert_eq!(schema.missing().await, missing);
}

#[tokio::test]
async fn under_a_migration_lock_a_failed_alter_is_returned_without_rechecking() {
    let schema = IncompleteSchema::new().await;
    let locked = Locked(schema.driver.clone());
    let missing = [(TABLE, "created_by_type"), (TABLE, "deleted_by_type")];
    assert_eq!(
        columns::add(&schema.database, &locked, KIND, &missing).await,
        Err(TaskStoreError::Unavailable)
    );
    assert_eq!(schema.missing().await, [(TABLE, "deleted_by_type")]);
}

#[tokio::test]
async fn a_table_missing_extended_columns_and_indexes_is_completed_at_startup() {
    let schema = IncompleteSchema::new().await;
    // 构造缺少死信索引、Cron 声明索引及扩展列的存量表结构。
    for statement in [
        format!("DROP INDEX {}", DEAD_INDEX.name),
        format!("DROP INDEX {}", DECLARED_INDEX.name),
        "DROP INDEX kxed_task_due".to_owned(),
        format!("CREATE INDEX kxed_task_due ON {TABLE} (namespace, state, due_unix_ms, id) WHERE state < 6"),
    ] {
        schema.database.execute_unprepared(&statement).await.unwrap();
    }
    let extended = catalog::RECORD_COLUMNS
        .into_iter()
        .chain([catalog::TRACE_COLUMN, catalog::EXCLUSIVE_COLUMN]);
    for column in extended.clone() {
        schema
            .database
            .execute_unprepared(&format!("ALTER TABLE {TABLE} DROP COLUMN {column}"))
            .await
            .unwrap();
    }
    let mut missing = schema.missing().await;
    missing.sort_unstable();
    let mut expected: Vec<_> = extended
        .chain(["deleted_by_type"])
        .map(|column| (TABLE, column))
        .collect();
    expected.sort_unstable();
    assert_eq!(missing, expected);
    super::initialize(&schema.database, schema.driver.as_ref(), KIND)
        .await
        .unwrap();
    assert!(schema.missing().await.is_empty());
    let catalog = catalog::inspect(&schema.database, schema.driver.as_ref(), KIND)
        .await
        .unwrap();
    assert!(catalog.complete());
}
