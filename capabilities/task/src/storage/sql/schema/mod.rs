use super::driver::{Driver, Index};
use super::TaskStoreError;
use kxed_core::audit::{audit_column_definitions, ActorIdKind};
use sea_orm::{ConnectionTrait, DatabaseConnection, DatabaseTransaction};

mod catalog;
mod columns;
#[cfg(all(test, feature = "storage-sqlite"))]
mod tests;

/// 只有终态记录的 `expires` 大于 0；回收查询带上这条字面谓词才能使用保留索引。
pub(super) const RETAINED: &str = "expires > 0";

/// 领取把状态推进到执行中并写入正的 `lease_until`，此后直到释放或结束都保持为正；
/// 接管过期租约的领取分段带上这条字面谓词，才能只读过期的行而不逐行回表检查仍在执行的任务。
pub(super) const LEASED: &str = "lease_until > 0";

/// 状态码 6 起为终态。due 索引只收录未结束的行，不带这条字面谓词的按主键读取就无法选用它；
/// PostgreSQL 在新 namespace 统计过期时曾把 `namespace AND id IN (…)` 规划成 due 索引 skip scan。
pub(super) const PENDING: &str = "state < 6";

const LEASE_INDEX: Index = Index {
    only: Some(LEASED),
    ..Index::new("kxed_task_lease", "namespace, state, lease_until, id")
};

/// 表、索引与审计列都齐全时只读目录，不执行 DDL。
pub(super) async fn initialize(
    database: &DatabaseConnection,
    driver: &dyn Driver,
    kind: ActorIdKind,
) -> Result<(), TaskStoreError> {
    if catalog::inspect(database, driver, kind).await?.complete() {
        return Ok(());
    }
    let lock = driver.migration_lock();
    let unbounded = driver.unbounded_ddl();
    if lock.is_none() && unbounded.is_none() {
        return migrate_all(database, driver, kind).await;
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
        migrated = migrate_all(&transaction, driver, kind).await;
    }
    if let Some(leave) = unbounded.and_then(|unbounded| unbounded.leave) {
        let restored = execute(&transaction, leave).await;
        migrated = migrated.and(restored);
    }
    migrated?;
    transaction
        .commit()
        .await
        .map_err(crate::storage::backend::unavailable)
}

async fn execute(transaction: &DatabaseTransaction, statement: &str) -> Result<(), TaskStoreError> {
    transaction
        .execute_unprepared(statement)
        .await
        .map(drop)
        .map_err(crate::storage::backend::unavailable)
}

async fn migrate_all(
    database: &impl ConnectionTrait,
    driver: &dyn Driver,
    kind: ActorIdKind,
) -> Result<(), TaskStoreError> {
    let catalog = catalog::inspect(database, driver, kind).await?;
    if catalog.complete() {
        return Ok(());
    }
    if !catalog.objects {
        migrate(database, driver, kind).await?;
        super::cron::schema::migrate(database, driver, kind).await?;
        super::graph::schema::migrate(database, driver, kind).await?;
    } else if catalog.lease_missing {
        add_lease_index(database, driver, kind).await?;
    }
    columns::add(database, driver, kind, &catalog.missing).await?;
    if catalog::inspect(database, driver, kind).await?.complete() {
        Ok(())
    } else {
        Err(TaskStoreError::CorruptRecord)
    }
}

async fn migrate(
    database: &impl ConnectionTrait,
    driver: &dyn Driver,
    kind: ActorIdKind,
) -> Result<(), TaskStoreError> {
    let dialect = driver.dialect();
    let binary = dialect.binary;
    let options = dialect.table_options;
    let audit = audit_column_definitions(dialect.audit, kind);
    // 部分索引让无幂等键的接纳不写幂等与保留索引；同步提交每多改一棵 B-tree 就多写一页。
    // 主键以 id 开头：以 namespace 开头时，新 namespace 统计过期下主键与 due 索引估价相同，领取会扫整个 namespace。
    let (indexes, statements) = driver.indexes(
        "kxed_task_records",
        &[
            Index {
                unique: true,
                only: Some("idempotency IS NOT NULL"),
                ..Index::new("kxed_task_idempotency", "namespace, idempotency")
            },
            Index {
                only: Some(PENDING),
                ..Index::new("kxed_task_due", "namespace, state, due_unix_millis, id")
            },
            Index {
                only: Some(RETAINED),
                ..Index::new("kxed_task_retention", "namespace, expires, id")
            },
            LEASE_INDEX,
        ],
    );
    let statement = format!(
        "CREATE TABLE IF NOT EXISTS kxed_task_records (
            namespace VARCHAR(128) NOT NULL,
            id VARCHAR(32) NOT NULL,
            incarnation VARCHAR(32) NOT NULL,
            format_version BIGINT NOT NULL,
            kind BIGINT NOT NULL,
            identity VARCHAR(512) NOT NULL,
            version BIGINT NOT NULL,
            input {binary} NOT NULL,
            due_unix_millis BIGINT NOT NULL,
            scheduled BIGINT NOT NULL,
            state BIGINT NOT NULL,
            idempotency VARCHAR(64),
            fingerprint VARCHAR(64) NOT NULL,
            generation BIGINT NOT NULL,
            owner VARCHAR(32),
            lease_until BIGINT NOT NULL,
            result {binary},
            expires BIGINT NOT NULL,
            {audit},
            PRIMARY KEY (id, namespace){indexes}
        ){options}"
    );
    database
        .execute_unprepared(&statement)
        .await
        .map_err(crate::storage::backend::unavailable)?;
    for statement in statements {
        database
            .execute_unprepared(&statement)
            .await
            .map_err(crate::storage::backend::unavailable)?;
    }
    Ok(())
}

/// 只给其余索引齐全的表补租约索引，不改动其他索引。
async fn add_lease_index(
    database: &impl ConnectionTrait,
    driver: &dyn Driver,
    kind: ActorIdKind,
) -> Result<(), TaskStoreError> {
    let statement = driver.add_index("kxed_task_records", &LEASE_INDEX);
    if let Err(error) = database.execute_unprepared(&statement).await {
        // 没有迁移锁的数据库上另一个进程可能刚建了同一索引，复查到索引已存在即视为成功。
        if driver.migration_lock().is_some()
            || catalog::inspect(database, driver, kind)
                .await?
                .lease_missing
        {
            return Err(crate::storage::backend::unavailable(error));
        }
    }
    Ok(())
}
