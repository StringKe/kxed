//! 迁移锁的后端策略路由、PostgreSQL/MySQL/TiDB 会话锁实现与 MySQL/TiDB 无待跑迁移只读快速路径。

use super::plan::CombinedMigrator;
use super::registry::query_all_models;
use super::{MAX_LOCK_NAME, MigrationLock, SerializedMigration};
use sea_orm::{
    ConnectionTrait, DatabaseConnection, DatabaseTransaction, DbBackend, DbErr, Statement,
};
use sea_orm_migration::{MigrationStatus, MigratorTrait, MigratorTraitSelf};

/// 迁移串行化所采用的底层数据库会话/事务锁策略。
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) enum MigrationLockKind {
    PostgresAdvisory,
    /// MySQL 与 TiDB（实测 TiDB v8.5.8 与 TiDB Cloud 均支持真互斥 `GET_LOCK` 且断连自动释放）。
    MysqlGetLock,
    SqliteImmediate,
}

/// 按数据库后端路由原生串行迁移锁策略。
pub(crate) fn lock_kind_for(backend: DbBackend) -> Result<MigrationLockKind, DbErr> {
    match backend {
        DbBackend::Postgres => Ok(MigrationLockKind::PostgresAdvisory),
        DbBackend::MySql => Ok(MigrationLockKind::MysqlGetLock),
        DbBackend::Sqlite => Ok(MigrationLockKind::SqliteImmediate),
        other => Err(DbErr::BackendNotSupported {
            db: other.as_str(),
            ctx: "kxed serialized migration",
        }),
    }
}

/// MySQL/TiDB 上若迁移表已存在且无 pending 迁移，返回 `true` 跳过 `GET_LOCK` 零加锁放行。
pub(crate) async fn is_static_up_to_date<M: MigratorTrait>(
    db: &DatabaseConnection,
) -> Result<bool, DbErr> {
    if db.get_database_backend() != DbBackend::MySql {
        return Ok(false);
    }
    has_no_pending_static::<M>(db).await
}

/// 只读检查静态 `MigratorTrait` 是否已建元表且无待执行迁移；读错时保守回退到加锁路径。
pub(crate) async fn has_no_pending_static<M: MigratorTrait>(
    db: &DatabaseConnection,
) -> Result<bool, DbErr> {
    let Ok(migrations) = M::get_migration_with_status_read_only(db).await else {
        return Ok(false);
    };
    if migrations.is_empty() {
        return Ok(query_all_models(db, M::migration_table_name())
            .await
            .is_ok());
    }
    Ok(migrations
        .iter()
        .all(|migration| migration.status() == MigrationStatus::Applied))
}

/// MySQL/TiDB 上对运行期聚合迁移器执行只读快速路径检查。
pub(crate) async fn is_combined_up_to_date(
    db: &DatabaseConnection,
    migrator: &CombinedMigrator,
) -> Result<bool, DbErr> {
    if db.get_database_backend() != DbBackend::MySql {
        return Ok(false);
    }
    has_no_pending_combined(db, migrator).await
}

/// 只读检查 `CombinedMigrator` 是否已建元表且无待执行迁移；读错时保守回退到加锁路径。
pub(crate) async fn has_no_pending_combined(
    db: &DatabaseConnection,
    migrator: &CombinedMigrator,
) -> Result<bool, DbErr> {
    let Ok(states) = migrator.status_read_only(db).await else {
        return Ok(false);
    };
    if states.is_empty() {
        return Ok(query_all_models(db, migrator.migration_table_name())
            .await
            .is_ok());
    }
    Ok(states.iter().all(|state| state.applied))
}

pub(crate) fn validate_lock_name(name: &str) -> Result<(), DbErr> {
    if name.is_empty() || name.chars().count() > MAX_LOCK_NAME {
        return Err(DbErr::Custom(format!(
            "migration lock name must be 1..={MAX_LOCK_NAME} characters"
        )));
    }
    Ok(())
}

pub(crate) async fn up_static<M: MigratorTrait>(
    db: &DatabaseConnection,
    lock: MigrationLock,
    steps: Option<u32>,
) -> Result<Vec<String>, DbErr> {
    validate_lock_name(&lock.name)?;
    if is_static_up_to_date::<M>(db).await? {
        return Ok(Vec::new());
    }
    SerializedMigration::begin(db, lock)
        .await?
        .apply::<M>(steps)
        .await
}

pub(crate) async fn up_combined(
    migrator: &CombinedMigrator,
    db: &DatabaseConnection,
    lock: MigrationLock,
    steps: Option<u32>,
) -> Result<Vec<String>, DbErr> {
    validate_lock_name(&lock.name)?;
    if is_combined_up_to_date(db, migrator).await? {
        return Ok(Vec::new());
    }
    SerializedMigration::begin(db, lock)
        .await?
        .apply_self(migrator, steps)
        .await
}

pub(crate) async fn postgres_lock(
    transaction: &DatabaseTransaction,
    lock: &MigrationLock,
) -> Result<(), DbErr> {
    // 0 表示不限时，至少取 1ms；PostgreSQL 的上限是 i32::MAX 毫秒。
    let millis = lock
        .wait
        .as_millis()
        .clamp(1, u128::from(i32::MAX.unsigned_abs()));
    let bounded = format!("SET LOCAL lock_timeout = '{millis}ms'");
    transaction.execute_unprepared(&bounded).await?;
    let acquire = Statement::from_sql_and_values(
        DbBackend::Postgres,
        "SELECT pg_advisory_xact_lock(hashtextextended($1, 0))",
        [lock.name.to_string().into()],
    );
    transaction.query_one_raw(acquire).await?;
    transaction
        .execute_unprepared("SET LOCAL lock_timeout = DEFAULT")
        .await
        .map(drop)
}

pub(crate) async fn mysql_lock(
    transaction: &DatabaseTransaction,
    lock: &MigrationLock,
) -> Result<(), DbErr> {
    let seconds = i64::try_from(lock.wait.as_secs().max(1)).unwrap_or(i64::MAX);
    let acquire = Statement::from_sql_and_values(
        DbBackend::MySql,
        "SELECT CAST(COALESCE(GET_LOCK(?, ?), 0) AS SIGNED) AS locked",
        [lock.name.to_string().into(), seconds.into()],
    );
    let locked = transaction
        .query_one_raw(acquire)
        .await?
        .map(|row| row.try_get::<i64>("", "locked"))
        .transpose()?;
    if locked == Some(1) {
        return Ok(());
    }
    Err(DbErr::Custom(format!(
        "migration lock {} was not acquired within {seconds}s",
        lock.name
    )))
}

pub(crate) async fn mysql_release(
    transaction: &DatabaseTransaction,
    name: &str,
) -> Result<(), DbErr> {
    let release =
        Statement::from_sql_and_values(DbBackend::MySql, "SELECT RELEASE_LOCK(?)", [name.into()]);
    transaction.query_one_raw(release).await.map(drop)
}

#[cfg(all(test, feature = "seaorm-sqlite"))]
mod tests {
    use super::{MigrationLockKind, has_no_pending_combined, has_no_pending_static, lock_kind_for};
    use crate::seaorm::migration::plan::CombinedMigrator;
    use sea_orm::{ConnectionTrait, Database, DatabaseConnection, DbBackend, DbErr, Statement};
    use sea_orm_migration::async_trait::async_trait;
    use sea_orm_migration::{MigrationName, MigrationTrait, MigratorTrait, SchemaManager};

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

    impl MigrationName for CreateTags {
        fn name(&self) -> &str {
            "m20261222_000002_create_tags"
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

    async fn table_exists(db: &DatabaseConnection, table: &str) -> bool {
        let stmt = Statement::from_sql_and_values(
            db.get_database_backend(),
            "SELECT COUNT(*) FROM sqlite_master WHERE type = 'table' AND name = ?",
            [table.into()],
        );
        let row = db.query_one_raw(stmt).await.unwrap().unwrap();
        row.try_get_by_index::<i64>(0).unwrap() > 0
    }

    #[test]
    fn backend_routing_selects_native_session_lock_per_backend() {
        assert_eq!(
            lock_kind_for(DbBackend::Postgres).unwrap(),
            MigrationLockKind::PostgresAdvisory
        );
        assert_eq!(
            lock_kind_for(DbBackend::MySql).unwrap(),
            MigrationLockKind::MysqlGetLock
        );
        assert_eq!(
            lock_kind_for(DbBackend::Sqlite).unwrap(),
            MigrationLockKind::SqliteImmediate
        );
    }

    #[tokio::test]
    async fn readonly_fast_path_skips_only_when_table_exists_and_nothing_pending() {
        let dir = tempfile::tempdir().unwrap();
        let url = format!(
            "sqlite://{}?mode=rwc",
            dir.path().join("m.sqlite").display()
        );
        let db = Database::connect(url).await.unwrap();

        assert!(!has_no_pending_static::<SingleMigrator>(&db).await.unwrap());
        assert!(!has_no_pending_static::<EmptyMigrator>(&db).await.unwrap());
        assert!(!table_exists(&db, "seaql_migrations").await);

        SingleMigrator::up(&db, None).await.unwrap();
        assert!(has_no_pending_static::<SingleMigrator>(&db).await.unwrap());
        assert!(!has_no_pending_static::<EmptyMigrator>(&db).await.unwrap());
        assert!(!has_no_pending_static::<TwoStepMigrator>(&db).await.unwrap());

        let probe = kxed_core::plugin::ProcessLocalProbe::new(
            kxed_core::ConfigLoader::testing().load().unwrap(),
            Vec::new(),
        );
        let combined =
            CombinedMigrator::from_probe(&probe, Some(SingleMigrator::migrations), None, true);
        let combined_dir = tempfile::tempdir().unwrap();
        let combined_url = format!(
            "sqlite://{}?mode=rwc",
            combined_dir.path().join("c.sqlite").display()
        );
        let combined_db = Database::connect(combined_url).await.unwrap();
        assert!(
            !has_no_pending_combined(&combined_db, &combined)
                .await
                .unwrap()
        );
        sea_orm_migration::MigratorTraitSelf::up(&combined, &combined_db, None)
            .await
            .unwrap();
        assert!(
            has_no_pending_combined(&combined_db, &combined)
                .await
                .unwrap()
        );
    }
}
