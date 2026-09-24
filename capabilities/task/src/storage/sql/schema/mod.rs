use super::{driver::Driver, TaskStoreError};
use sea_orm::{ConnectionTrait, DatabaseConnection};

mod catalog;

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
            .map_err(|_| TaskStoreError::Unavailable)?;
        if !catalog::complete(&transaction, driver).await? {
            migrate_all(&transaction, driver).await?;
        }
        transaction
            .commit()
            .await
            .map_err(|_| TaskStoreError::Unavailable)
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
    let (indexes, statements) = driver.indexes(
        "kxed_task_records",
        &[
            ("kxed_task_due", "namespace, state, due_unix_millis, id"),
            ("kxed_task_lease", "namespace, state, lease_until, id"),
            ("kxed_task_expiry", "namespace, state, expires, id"),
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
            PRIMARY KEY (namespace, id),
            UNIQUE (namespace, idempotency){indexes}
        ){options}"
    );
    database
        .execute_unprepared(&statement)
        .await
        .map_err(|_| TaskStoreError::Unavailable)?;
    for statement in statements {
        database
            .execute_unprepared(&statement)
            .await
            .map_err(|_| TaskStoreError::Unavailable)?;
    }
    Ok(())
}
