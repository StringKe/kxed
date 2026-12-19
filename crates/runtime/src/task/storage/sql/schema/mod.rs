use super::driver::{Driver, Index};
use super::{TaskStoreError, TaskTables};
use kxed_core::audit::{audit_column_definitions, ActorIdKind};
use sea_orm::{ConnectionTrait, DatabaseConnection, DatabaseTransaction};

pub(super) mod catalog;
#[cfg(feature = "task-postgres")]
mod concurrent;
#[cfg(feature = "task-mysql")]
mod mysql;
#[cfg(all(test, feature = "task-sqlite"))]
mod tests;
mod unique;

/// 只有终态记录的 `expires` 大于 0；回收查询带上这条字面谓词才能使用保留索引。
pub(super) const RETAINED: &str = "expires > 0";

/// 领取将状态推进至执行中并写入正数 `lease_until`（直至释放或结算）；接管过期租约的分段携带该字面谓词以仅扫描带租约的行。
pub(super) const LEASED: &str = "lease_until > 0";

/// 状态码小于 6 表示任务未结束。due 部分索引仅收录未结束行，按主键查询须携带该字面谓词方可命中索引，避免统计信息过期时退化为索引跳跃扫描。
pub(super) const PENDING: &str = "state < 6";

/// 字面量须与 `FORMAT` 相同；启动格式扫描带上这条字面谓词才能使用格式索引。
pub(super) const OTHER_FORMAT: &str = "format_version <> 1";

/// 字面量须与死信状态码相同；死信查询带上这条字面谓词才能使用死信索引。
pub(super) const DEAD: &str = "state = 11";

fn record_indexes(tables: &TaskTables) -> [Index; 6] {
    // 部分索引避免无幂等键接纳额外写入幂等与保留 B-tree；主键以 id 为首列，防止新命名空间统计信息过期时领取退化为全命名空间扫描。
    [
        Index {
            unique: true,
            only: Some("idempotency IS NOT NULL"),
            ..Index::new(tables.records_idempotency_index(), "namespace, idempotency")
        },
        Index {
            only: Some(PENDING),
            ..Index::new(
                tables.records_due_index(),
                "namespace, state, priority, due_unix_ms, id",
            )
        },
        Index {
            only: Some(RETAINED),
            ..Index::new(tables.records_retention_index(), "namespace, expires, id")
        },
        Index {
            only: Some(LEASED),
            ..Index::new(
                tables.records_lease_index(),
                "namespace, state, lease_until, id",
            )
        },
        Index {
            only: Some(OTHER_FORMAT),
            partial_only: true,
            ..Index::new(tables.records_other_format_index(), "namespace")
        },
        Index {
            only: Some(DEAD),
            ..Index::new(
                tables.records_dead_index(),
                "namespace, state, dead_unix_ms, id",
            )
        },
    ]
}

fn indexes(tables: &TaskTables) -> impl Iterator<Item = (&str, Index)> {
    record_indexes(tables)
        .into_iter()
        .map(|index| (tables.records.as_str(), index))
        .chain(
            super::cron::schema::indexes(tables)
                .into_iter()
                .map(|index| (tables.cron_schedules.as_str(), index)),
        )
}

fn builds(driver: &dyn Driver, index: &Index) -> bool {
    !index.partial_only || driver.partial_indexes()
}

/// 表、索引与审计列都齐全时只读目录，不执行 DDL。
pub(super) async fn initialize(
    database: &DatabaseConnection,
    driver: &dyn Driver,
    kind: ActorIdKind,
    tables: &TaskTables,
) -> Result<(), TaskStoreError> {
    if catalog::is_complete(database, driver, kind, tables).await? {
        return Ok(());
    }
    #[cfg(feature = "task-postgres")]
    if matches!(
        database.inner,
        sea_orm::DatabaseConnectionType::SqlxPostgresPoolConnection(_)
    ) {
        concurrent::add(database, tables).await?;
    }
    let lock = driver.migration_lock();
    let unbounded = driver.unbounded_ddl();
    if lock.is_none() && unbounded.is_none() {
        return migrate_all(database, driver, kind, tables).await;
    }
    // 事务把全部 DDL 固定在同一条连接上，解除的等待上限不会落到其他连接。
    let transaction = super::transaction::begin(database, driver).await?;
    if let Some(unbounded) = unbounded {
        execute(&transaction, unbounded.enter).await?;
    }
    let mut migrated = match lock {
        Some(lock) => execute(&transaction, lock).await,
        None => Ok(()),
    };
    if migrated.is_ok() {
        migrated = migrate_all(&transaction, driver, kind, tables).await;
    }
    if let Some(leave) = unbounded.and_then(|unbounded| unbounded.leave) {
        let restored = execute(&transaction, leave).await;
        migrated = migrated.and(restored);
    }
    migrated?;
    transaction
        .commit()
        .await
        .map_err(|error| super::acquire::acquire_or_unavailable(database, error))
}

async fn execute(transaction: &DatabaseTransaction, statement: &str) -> Result<(), TaskStoreError> {
    transaction
        .execute_unprepared(statement)
        .await
        .map(drop)
        .map_err(crate::task::storage::backend::unavailable)
}

async fn migrate_all(
    database: &impl ConnectionTrait,
    driver: &dyn Driver,
    kind: ActorIdKind,
    tables: &TaskTables,
) -> Result<(), TaskStoreError> {
    if catalog::is_complete(database, driver, kind, tables).await? {
        return Ok(());
    }
    migrate(database, driver, kind, tables).await?;
    super::cron::schema::migrate(database, driver, kind, tables).await?;
    super::graph::schema::migrate(database, driver, kind, tables).await?;
    if catalog::is_complete(database, driver, kind, tables).await? {
        return Ok(());
    }
    #[cfg(feature = "task-mysql")]
    if database.get_database_backend() == sea_orm::DbBackend::MySql {
        mysql::add(database, driver, tables).await?;
        if catalog::is_complete(database, driver, kind, tables).await? {
            return Ok(());
        }
    }
    Err(TaskStoreError::CorruptRecord)
}

async fn migrate(
    database: &impl ConnectionTrait,
    driver: &dyn Driver,
    kind: ActorIdKind,
    tables: &TaskTables,
) -> Result<(), TaskStoreError> {
    let dialect = driver.dialect();
    let binary = dialect.binary;
    let options = dialect.table_options;
    let audit = audit_column_definitions(dialect.audit, kind);
    let trace = catalog::trace_type(dialect.audit);
    let records = tables.records.as_str();
    let indexes: Vec<_> = record_indexes(tables)
        .into_iter()
        .filter(|index| builds(driver, index))
        .collect();
    let (indexes, statements) = driver.indexes(records, &indexes);
    let statement = format!(
        "CREATE TABLE IF NOT EXISTS {records} (
            namespace VARCHAR(128) NOT NULL,
            id VARCHAR(32) NOT NULL,
            incarnation VARCHAR(32) NOT NULL,
            format_version BIGINT NOT NULL,
            kind BIGINT NOT NULL,
            name VARCHAR(512) NOT NULL,
            version BIGINT NOT NULL,
            input {binary} NOT NULL,
            due_unix_ms BIGINT NOT NULL,
            scheduled BIGINT NOT NULL,
            state BIGINT NOT NULL,
            idempotency VARCHAR(64),
            fingerprint VARCHAR(64) NOT NULL,
            generation BIGINT NOT NULL,
            owner VARCHAR(32),
            lease_until BIGINT NOT NULL,
            result {binary},
            expires BIGINT NOT NULL,
            cp_generation BIGINT NOT NULL DEFAULT 0,
            cp_attempt BIGINT NOT NULL DEFAULT 0,
            cp_sequence BIGINT NOT NULL DEFAULT 0,
            unexplained BIGINT NOT NULL DEFAULT 0,
            dead_unix_ms BIGINT NOT NULL DEFAULT 0,
            priority BIGINT NOT NULL DEFAULT 0,
            trace_parent {trace} NULL,
            exclusive_key VARCHAR(128) NULL,
            exclusive_mode BIGINT NOT NULL DEFAULT 0,
            {audit},
            PRIMARY KEY (id, namespace){indexes}
        ){options}"
    );
    database
        .execute_unprepared(&statement)
        .await
        .map_err(crate::task::storage::backend::unavailable)?;
    for statement in statements {
        database
            .execute_unprepared(&statement)
            .await
            .map_err(crate::task::storage::backend::unavailable)?;
    }
    Ok(())
}
