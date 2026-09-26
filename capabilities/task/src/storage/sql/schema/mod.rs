use super::driver::{Driver, Index};
use super::TaskStoreError;
use sea_orm::{ConnectionTrait, DatabaseConnection};

mod catalog;

/// 只有终态记录的 `expires` 大于 0；回收查询带上这条字面谓词才能使用保留索引。
pub(super) const RETAINED: &str = "expires > 0";

pub(super) async fn initialize(
    database: &DatabaseConnection,
    driver: &dyn Driver,
) -> Result<(), TaskStoreError> {
    if catalog::complete(database, driver).await? {
        return Ok(());
    }
    if let Some(lock) = driver.migration_lock() {
        let transaction = super::transaction::begin(database, driver).await?;
        transaction
            .execute_unprepared(lock)
            .await
            .map_err(crate::storage::backend::unavailable)?;
        if !catalog::complete(&transaction, driver).await? {
            migrate_all(&transaction, driver).await?;
        }
        transaction
            .commit()
            .await
            .map_err(crate::storage::backend::unavailable)
    } else {
        migrate_all(database, driver).await
    }
}

async fn migrate_all(
    database: &impl ConnectionTrait,
    driver: &dyn Driver,
) -> Result<(), TaskStoreError> {
    migrate(database, driver).await?;
    super::cron::schema::migrate(database, driver).await?;
    super::graph::schema::migrate(database, driver).await?;
    if catalog::complete(database, driver).await? {
        Ok(())
    } else {
        Err(TaskStoreError::CorruptRecord)
    }
}

async fn migrate(
    database: &impl ConnectionTrait,
    driver: &dyn Driver,
) -> Result<(), TaskStoreError> {
    let dialect = driver.dialect();
    let binary = dialect.binary;
    let options = dialect.table_options;
    // 部分索引让无幂等键的接纳不写幂等与保留索引；同步提交每多改一棵 B-tree 就多写一页。
    let (indexes, statements) = driver.indexes(
        "kxed_task_records",
        &[
            Index {
                unique: true,
                only: Some("idempotency IS NOT NULL"),
                ..Index::new("kxed_task_idempotency", "namespace, idempotency")
            },
            Index::new("kxed_task_due", "namespace, state, due_unix_millis, id"),
            Index {
                only: Some(RETAINED),
                ..Index::new("kxed_task_retention", "namespace, expires, id")
            },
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
            PRIMARY KEY (namespace, id){indexes}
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
