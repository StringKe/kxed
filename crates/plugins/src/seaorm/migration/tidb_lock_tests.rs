use super::lock::{
    has_no_pending_combined, has_no_pending_static, is_retryable_create_table_error,
    is_schema_changed_error, lock_kind_for, resolve_lock_kind, MigrationLockKind,
};
use super::plan::CombinedMigrator;
use super::tidb_lock::{
    acquire_table_lease_with_config, current_time_ms, ensure_lock_table, release_table_lease,
    try_acquire_once, TableLeaseConfig,
};
use sea_orm::{ConnectionTrait, Database, DatabaseConnection, DbBackend, DbErr, Statement};
use sea_orm_migration::async_trait::async_trait;
use sea_orm_migration::{MigrationName, MigrationTrait, MigratorTrait, SchemaManager};
use std::sync::atomic::{AtomicUsize, Ordering};
use std::sync::Arc;
use std::time::{Duration, Instant};

const SHORT_LEASE: Duration = Duration::from_millis(140);
const SHORT_RENEW: Duration = Duration::from_millis(35);
const SHORT_POLL: Duration = Duration::from_millis(15);
const HOLD_WINDOW: Duration = Duration::from_millis(45);
const LONG_HOLD_WINDOW: Duration = Duration::from_millis(240);
const SHORT_WAIT: Duration = Duration::from_millis(90);
const GENEROUS_WAIT: Duration = Duration::from_secs(3);
const PAST_OFFSET_MS: i64 = 5_000;

fn fast_config() -> TableLeaseConfig {
    TableLeaseConfig {
        lease_duration: SHORT_LEASE,
        renew_interval: SHORT_RENEW,
        poll_interval: SHORT_POLL,
    }
}

fn sqlite_url(directory: &tempfile::TempDir) -> String {
    format!(
        "sqlite://{}?mode=rwc",
        directory.path().join("tidb_lock.sqlite").display()
    )
}

async fn lock_row(db: &DatabaseConnection, lock_name: &str) -> Option<(String, i64)> {
    let stmt = Statement::from_sql_and_values(
        db.get_database_backend(),
        "SELECT owner, lease_until_ms FROM kxed_migration_locks WHERE lock_name = ?",
        [lock_name.into()],
    );
    let row = db.query_one_raw(stmt).await.unwrap()?;
    Some((
        row.try_get::<String>("", "owner").unwrap(),
        row.try_get::<i64>("", "lease_until_ms").unwrap(),
    ))
}

async fn table_exists(db: &DatabaseConnection, table: &str) -> bool {
    let stmt = Statement::from_sql_and_values(
        db.get_database_backend(),
        "SELECT COUNT(*) FROM sqlite_master WHERE type = 'table' AND name = ?",
        [table.into()],
    );
    let row = db.query_one_raw(stmt).await.unwrap().unwrap();
    row.try_get_by_index::<i64>(0).unwrap() > 0
}

#[tokio::test]
async fn dialect_routing_selects_expected_lock_kind_per_backend() {
    assert_eq!(
        lock_kind_for(DbBackend::Postgres, false).unwrap(),
        MigrationLockKind::PostgresAdvisory
    );
    assert_eq!(
        lock_kind_for(DbBackend::MySql, false).unwrap(),
        MigrationLockKind::MysqlGetLock
    );
    assert_eq!(
        lock_kind_for(DbBackend::MySql, true).unwrap(),
        MigrationLockKind::TiDbTableLease
    );
    assert_eq!(
        lock_kind_for(DbBackend::Sqlite, false).unwrap(),
        MigrationLockKind::SqliteImmediate
    );

    use crate::seaorm::pool::dialect::{
        classify_mysql_dialect, MYSQL_DIALECT_MYSQL, MYSQL_DIALECT_TIDB,
    };
    assert_eq!(
        classify_mysql_dialect("8.0.11-TiDB-v8.5.0-serverless"),
        MYSQL_DIALECT_TIDB
    );
    assert_eq!(classify_mysql_dialect("8.0.36"), MYSQL_DIALECT_MYSQL);
    #[cfg(feature = "seaorm-mysql")]
    {
        use crate::seaorm::pool::dialect::{is_tidb_dialect, MYSQL_DIALECT_TIDB_NO_FAIR_LOCKING};
        assert!(is_tidb_dialect(MYSQL_DIALECT_TIDB));
        assert!(is_tidb_dialect(MYSQL_DIALECT_TIDB_NO_FAIR_LOCKING));
        assert!(!is_tidb_dialect(MYSQL_DIALECT_MYSQL));
    }

    let db = Database::connect("sqlite::memory:").await.unwrap();
    assert_eq!(
        resolve_lock_kind(&db).await.unwrap(),
        MigrationLockKind::SqliteImmediate
    );
}

#[test]
fn retryable_error_classification_covers_8028_and_1050() {
    let e8028 = DbErr::Custom("8028 (HY000): Information schema is changed".to_owned());
    let e1050 =
        DbErr::Custom("1050 (42S01): Table 'kxed_migration_locks' already exists".to_owned());
    let auth_err = DbErr::Custom("1045 (28000): Access denied".to_owned());

    assert!(is_retryable_create_table_error(&e8028));
    assert!(is_retryable_create_table_error(&e1050));
    assert!(!is_retryable_create_table_error(&auth_err));

    assert!(is_schema_changed_error(&e8028));
    assert!(!is_schema_changed_error(&e1050));
    assert!(!is_schema_changed_error(&auth_err));
}

#[tokio::test(flavor = "multi_thread")]
async fn table_lease_serializes_concurrent_contenders_on_sqlite() {
    let dir = tempfile::tempdir().unwrap();
    let url = sqlite_url(&dir);
    let db = Database::connect(url.as_str()).await.unwrap();
    let active = Arc::new(AtomicUsize::new(0));
    let max_seen = Arc::new(AtomicUsize::new(0));
    let completed = Arc::new(AtomicUsize::new(0));

    let tasks: Vec<_> = (0..4)
        .map(|_| {
            let db = db.clone();
            let active = Arc::clone(&active);
            let max_seen = Arc::clone(&max_seen);
            let completed = Arc::clone(&completed);
            tokio::spawn(async move {
                let lease = acquire_table_lease_with_config(
                    &db,
                    "kxed.concurrent",
                    GENEROUS_WAIT,
                    fast_config(),
                )
                .await
                .unwrap();
                let current = active.fetch_add(1, Ordering::SeqCst) + 1;
                max_seen.fetch_max(current, Ordering::SeqCst);
                tokio::time::sleep(HOLD_WINDOW).await;
                active.fetch_sub(1, Ordering::SeqCst);
                lease.release().await.unwrap();
                completed.fetch_add(1, Ordering::SeqCst);
            })
        })
        .collect();

    for task in tasks {
        task.await.unwrap();
    }
    assert_eq!(completed.load(Ordering::SeqCst), 4);
    assert_eq!(max_seen.load(Ordering::SeqCst), 1);
    assert!(lock_row(&db, "kxed.concurrent").await.is_none());
}

#[tokio::test]
async fn table_lease_times_out_when_held_by_another_owner() {
    let dir = tempfile::tempdir().unwrap();
    let db = Database::connect(sqlite_url(&dir)).await.unwrap();

    let holder = acquire_table_lease_with_config(&db, "kxed.timeout", GENEROUS_WAIT, fast_config())
        .await
        .unwrap();
    let error = acquire_table_lease_with_config(&db, "kxed.timeout", SHORT_WAIT, fast_config())
        .await
        .err()
        .expect("contender must time out while lock is actively held");
    assert!(
        error.to_string().contains("was not acquired within"),
        "{error}"
    );

    holder.release().await.unwrap();
    let next = acquire_table_lease_with_config(&db, "kxed.timeout", SHORT_WAIT, fast_config())
        .await
        .expect("lock must be acquirable immediately after release");
    next.release().await.unwrap();
    assert!(lock_row(&db, "kxed.timeout").await.is_none());
}

#[tokio::test]
async fn table_lease_background_renewal_prevents_stealing_during_long_ddl() {
    let dir = tempfile::tempdir().unwrap();
    let db = Database::connect(sqlite_url(&dir)).await.unwrap();

    let holder = acquire_table_lease_with_config(&db, "kxed.renew", GENEROUS_WAIT, fast_config())
        .await
        .unwrap();
    let initial_until = lock_row(&db, "kxed.renew").await.unwrap().1;

    tokio::time::sleep(LONG_HOLD_WINDOW).await;

    let (owner, renewed_until) = lock_row(&db, "kxed.renew").await.unwrap();
    assert_eq!(owner, holder.owner());
    assert!(
        renewed_until > initial_until,
        "expected renewal to extend lease_until_ms ({renewed_until} <= {initial_until})"
    );
    let stolen = try_acquire_once(&db, "kxed.renew", "intruder", SHORT_LEASE)
        .await
        .unwrap();
    assert!(!stolen, "active renewed lease must not be stolen");

    holder.release().await.unwrap();
    assert!(lock_row(&db, "kxed.renew").await.is_none());
}

#[tokio::test]
async fn table_lease_reclaims_expired_lease_atomically() {
    let dir = tempfile::tempdir().unwrap();
    let db = Database::connect(sqlite_url(&dir)).await.unwrap();
    ensure_lock_table(&db, Instant::now() + GENEROUS_WAIT)
        .await
        .unwrap();

    let expired_ms = current_time_ms() - PAST_OFFSET_MS;
    let seed = Statement::from_sql_and_values(
        db.get_database_backend(),
        "INSERT INTO kxed_migration_locks (lock_name, owner, lease_until_ms) VALUES (?, ?, ?)",
        [
            "kxed.expired".into(),
            "crashed-node".into(),
            expired_ms.into(),
        ],
    );
    db.execute_raw(seed).await.unwrap();

    let lease = acquire_table_lease_with_config(&db, "kxed.expired", SHORT_WAIT, fast_config())
        .await
        .expect("expired lease must be reclaimed immediately");
    let (owner, lease_until_ms) = lock_row(&db, "kxed.expired").await.unwrap();
    assert_eq!(owner, lease.owner());
    assert_ne!(owner, "crashed-node");
    assert!(lease_until_ms > current_time_ms() - 10);

    lease.release().await.unwrap();
    assert!(lock_row(&db, "kxed.expired").await.is_none());
}

#[tokio::test]
async fn release_only_deletes_matching_owner_and_protects_new_holder() {
    let dir = tempfile::tempdir().unwrap();
    let db = Database::connect(sqlite_url(&dir)).await.unwrap();
    ensure_lock_table(&db, Instant::now() + GENEROUS_WAIT)
        .await
        .unwrap();

    assert!(try_acquire_once(&db, "kxed.safe", "owner-a", SHORT_LEASE)
        .await
        .unwrap());
    // 模拟 owner-a 租约过期并被 owner-b 原子回收。
    let expire = Statement::from_sql_and_values(
        db.get_database_backend(),
        "UPDATE kxed_migration_locks SET lease_until_ms = ? WHERE lock_name = ?",
        [
            (current_time_ms() - PAST_OFFSET_MS).into(),
            "kxed.safe".into(),
        ],
    );
    db.execute_raw(expire).await.unwrap();

    assert!(try_acquire_once(&db, "kxed.safe", "owner-b", GENEROUS_WAIT)
        .await
        .unwrap());

    let deleted_by_stale = release_table_lease(&db, "kxed.safe", "owner-a")
        .await
        .unwrap();
    assert!(
        !deleted_by_stale,
        "stale owner must never delete a lock reclaimed by another owner"
    );
    let (current_owner, _) = lock_row(&db, "kxed.safe")
        .await
        .expect("owner-b lock must still exist");
    assert_eq!(current_owner, "owner-b");

    let deleted_by_owner = release_table_lease(&db, "kxed.safe", "owner-b")
        .await
        .unwrap();
    assert!(deleted_by_owner);
    assert!(lock_row(&db, "kxed.safe").await.is_none());
}

#[tokio::test]
async fn dropping_lease_stops_renewal_so_lock_expires_naturally() {
    let dir = tempfile::tempdir().unwrap();
    let db = Database::connect(sqlite_url(&dir)).await.unwrap();

    let lease = acquire_table_lease_with_config(&db, "kxed.drop", GENEROUS_WAIT, fast_config())
        .await
        .unwrap();
    drop(lease);

    let next = acquire_table_lease_with_config(&db, "kxed.drop", GENEROUS_WAIT, fast_config())
        .await
        .expect("dropped lease must stop renewing and expire for the next contender");
    next.release().await.unwrap();
}

struct SingleMigrator;
struct TwoStepMigrator;
struct EmptyMigrator;
struct CreateItems;
struct CreateTags;

impl MigrationName for CreateItems {
    fn name(&self) -> &str {
        "m20261222_000001_create_items"
    }
}

#[async_trait]
impl MigrationTrait for CreateItems {
    async fn up(&self, manager: &SchemaManager) -> Result<(), DbErr> {
        manager
            .get_connection()
            .execute_unprepared("CREATE TABLE items (id INTEGER NOT NULL PRIMARY KEY)")
            .await
            .map(drop)
    }
}

impl MigrationName for CreateTags {
    fn name(&self) -> &str {
        "m20261222_000002_create_tags"
    }
}

#[async_trait]
impl MigrationTrait for CreateTags {
    async fn up(&self, manager: &SchemaManager) -> Result<(), DbErr> {
        manager
            .get_connection()
            .execute_unprepared("CREATE TABLE tags (id INTEGER NOT NULL PRIMARY KEY)")
            .await
            .map(drop)
    }
}

#[async_trait]
impl MigratorTrait for SingleMigrator {
    fn migrations() -> Vec<Box<dyn MigrationTrait>> {
        vec![Box::new(CreateItems)]
    }
}

#[async_trait]
impl MigratorTrait for TwoStepMigrator {
    fn migrations() -> Vec<Box<dyn MigrationTrait>> {
        vec![Box::new(CreateItems), Box::new(CreateTags)]
    }
}

#[async_trait]
impl MigratorTrait for EmptyMigrator {
    fn migrations() -> Vec<Box<dyn MigrationTrait>> {
        Vec::new()
    }
}

#[tokio::test]
async fn readonly_fast_path_skips_only_when_table_exists_and_nothing_pending() {
    let dir = tempfile::tempdir().unwrap();
    let db = Database::connect(sqlite_url(&dir)).await.unwrap();

    assert!(!has_no_pending_static::<SingleMigrator>(&db).await.unwrap());
    assert!(!has_no_pending_static::<EmptyMigrator>(&db).await.unwrap());
    assert!(
        !table_exists(&db, "seaql_migrations").await,
        "read-only check must not create seaql_migrations"
    );

    SingleMigrator::up(&db, None).await.unwrap();
    assert!(has_no_pending_static::<SingleMigrator>(&db).await.unwrap());
    assert!(
        !has_no_pending_static::<EmptyMigrator>(&db).await.unwrap(),
        "unknown recorded migrations must fall back to the locked path"
    );
    assert!(!has_no_pending_static::<TwoStepMigrator>(&db).await.unwrap());
    assert!(
        !table_exists(&db, "kxed_migration_locks").await,
        "fast path must not touch kxed_migration_locks"
    );

    let empty_dir = tempfile::tempdir().unwrap();
    let empty_db = Database::connect(sqlite_url(&empty_dir)).await.unwrap();
    assert!(!has_no_pending_static::<EmptyMigrator>(&empty_db)
        .await
        .unwrap());
    EmptyMigrator::up(&empty_db, None).await.unwrap();
    assert!(has_no_pending_static::<EmptyMigrator>(&empty_db)
        .await
        .unwrap());

    let probe = kxed_core::plugin::ProcessLocalProbe::new(
        kxed_core::ConfigLoader::testing().load().unwrap(),
        Vec::new(),
    );
    let combined =
        CombinedMigrator::from_probe(&probe, Some(SingleMigrator::migrations), None, true);
    let combined_dir = tempfile::tempdir().unwrap();
    let combined_db = Database::connect(sqlite_url(&combined_dir)).await.unwrap();
    assert!(!has_no_pending_combined(&combined_db, &combined)
        .await
        .unwrap());
    assert!(!table_exists(&combined_db, "seaql_migrations").await);
    sea_orm_migration::MigratorTraitSelf::up(&combined, &combined_db, None)
        .await
        .unwrap();
    assert!(has_no_pending_combined(&combined_db, &combined)
        .await
        .unwrap());
    assert!(!table_exists(&combined_db, "kxed_migration_locks").await);
}
