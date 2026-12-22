//! 迁移锁的后端方言路由、PostgreSQL/MySQL 锁实现与 TiDB 只读快速路径。

use super::plan::CombinedMigrator;
use super::registry::query_all_models;
use super::{MigrationLock, SerializedMigration, MAX_LOCK_NAME};
use kxed_core::audit::SqlDialect;
use sea_orm::{
    ConnectionTrait, DatabaseConnection, DatabaseTransaction, DbBackend, DbErr, Statement,
};
use sea_orm_migration::{MigrationStatus, MigratorTrait, MigratorTraitSelf};

/// 迁移串行化所采用的底层锁策略。
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) enum MigrationLockKind {
    PostgresAdvisory,
    MysqlGetLock,
    TiDbTableLease,
    SqliteImmediate,
}

/// 按数据库后端与 MySQL 协议是否为 TiDB 路由锁策略。
pub(crate) fn lock_kind_for(
    backend: DbBackend,
    mysql_is_tidb: bool,
) -> Result<MigrationLockKind, DbErr> {
    match backend {
        DbBackend::Postgres => Ok(MigrationLockKind::PostgresAdvisory),
        DbBackend::MySql => Ok(if mysql_is_tidb {
            MigrationLockKind::TiDbTableLease
        } else {
            MigrationLockKind::MysqlGetLock
        }),
        DbBackend::Sqlite => Ok(MigrationLockKind::SqliteImmediate),
        other => Err(DbErr::BackendNotSupported {
            db: other.as_str(),
            ctx: "kxed serialized migration",
        }),
    }
}

/// 优先读取连接池级方言缓存，未知时按需执行一次 `VERSION()` 探测并回写缓存。
pub(crate) async fn resolve_lock_kind(db: &DatabaseConnection) -> Result<MigrationLockKind, DbErr> {
    let backend = db.get_database_backend();
    if backend != DbBackend::MySql {
        return lock_kind_for(backend, false);
    }
    #[cfg(feature = "seaorm-mysql")]
    {
        let cached = crate::seaorm::pool::dialect::lookup_mysql(db);
        if crate::seaorm::pool::dialect::is_tidb_dialect(cached) {
            return Ok(MigrationLockKind::TiDbTableLease);
        }
        if cached == crate::seaorm::pool::dialect::MYSQL_DIALECT_MYSQL {
            return Ok(MigrationLockKind::MysqlGetLock);
        }
    }
    let detected = crate::seaorm::connection::dialect::detect(db).await?;
    #[cfg(feature = "seaorm-mysql")]
    crate::seaorm::pool::dialect::record_sql_dialect(db, detected);
    lock_kind_for(backend, detected == SqlDialect::TiDb)
}

/// TiDB 上若迁移表已存在且无 pending 迁移，返回 `true` 跳过写锁表。
pub(crate) async fn is_static_up_to_date<M: MigratorTrait>(
    db: &DatabaseConnection,
) -> Result<bool, DbErr> {
    if resolve_lock_kind(db).await? != MigrationLockKind::TiDbTableLease {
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

/// TiDB 上对运行期聚合迁移器执行只读快速路径检查。
pub(crate) async fn is_combined_up_to_date(
    db: &DatabaseConnection,
    migrator: &CombinedMigrator,
) -> Result<bool, DbErr> {
    if resolve_lock_kind(db).await? != MigrationLockKind::TiDbTableLease {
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

pub(crate) fn is_retryable_create_table_error(error: &DbErr) -> bool {
    if crate::seaorm::connection::cause::ErrorCause::of(error)
        .code
        .as_deref()
        == Some("42S01")
        || matches!(mysql_error_number(error), Some(8028 | 1050))
    {
        return true;
    }
    let lower = error.to_string().to_ascii_lowercase();
    lower.contains("8028")
        || lower.contains("information schema is changed")
        || lower.contains("1050")
        || lower.contains("already exists")
}

pub(crate) fn is_schema_changed_error(error: &DbErr) -> bool {
    if mysql_error_number(error) == Some(8028) {
        return true;
    }
    let lower = error.to_string().to_ascii_lowercase();
    lower.contains("8028") || lower.contains("information schema is changed")
}

pub(crate) fn is_retryable_lock_op_error(error: &DbErr) -> bool {
    is_schema_changed_error(error)
        || crate::seaorm::connection::cause::ErrorCause::of(error).transient
}

fn mysql_error_number(error: &DbErr) -> Option<u16> {
    let (DbErr::Exec(sea_orm::RuntimeErr::SqlxError(sqlx))
    | DbErr::Query(sea_orm::RuntimeErr::SqlxError(sqlx))) = error
    else {
        return None;
    };
    let sea_orm::SqlxError::Database(db) = sqlx.as_ref() else {
        return None;
    };
    let text = db.to_string();
    let end = text.find(|c: char| !c.is_ascii_digit())?;
    let expected = db
        .code()
        .map_or_else(|| ": ".to_owned(), |code| format!(" ({code}): "));
    (end > 0 && text[end..].starts_with(&expected))
        .then(|| text[..end].parse().ok())
        .flatten()
}
