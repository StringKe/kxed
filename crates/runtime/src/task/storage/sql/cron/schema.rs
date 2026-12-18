use super::TaskStoreError;
use crate::task::storage::sql::driver::{Driver, Index};
use crate::task::storage::sql::TaskTables;
use kxed_core::audit::{audit_column_definitions, ActorIdKind};
use sea_orm::ConnectionTrait;

pub(in crate::task::storage::sql) fn indexes(tables: &TaskTables) -> [Index; 3] {
    [
        Index::new(tables.cron_due_index(), "namespace, state, next_due, id"),
        Index::new(tables.cron_expiry_index(), "namespace, state, expires, id"),
        Index::new(
            tables.cron_declared_index(),
            "namespace, kind, name, version, state, id",
        ),
    ]
}

pub(in crate::task::storage::sql) async fn migrate(
    database: &impl ConnectionTrait,
    driver: &dyn Driver,
    kind: ActorIdKind,
    tables: &TaskTables,
) -> Result<(), TaskStoreError> {
    let dialect = driver.dialect();
    let binary = dialect.binary;
    let options = dialect.table_options;
    let audit = audit_column_definitions(dialect.audit, kind);
    let schedules = tables.cron_schedules.as_str();
    let occurrences = tables.cron_occurrences.as_str();
    let (indexes, statements) = driver.indexes(schedules, &indexes(tables));
    database
        .execute_unprepared(&format!(
            "CREATE TABLE IF NOT EXISTS {schedules} (
            namespace VARCHAR(128) NOT NULL,
            id VARCHAR(32) NOT NULL,
            incarnation VARCHAR(32) NOT NULL,
            format_version BIGINT NOT NULL,
            kind BIGINT NOT NULL,
            name VARCHAR(512) NOT NULL,
            version BIGINT NOT NULL,
            input {binary} NOT NULL,
            fingerprint VARCHAR(64) NOT NULL,
            first_due BIGINT NOT NULL,
            next_due BIGINT,
            state BIGINT NOT NULL,
            expires BIGINT NOT NULL,
            {audit},
            PRIMARY KEY (id, namespace){indexes}
        ){options}"
        ))
        .await
        .map_err(crate::task::storage::backend::unavailable)?;
    database
        .execute_unprepared(&format!(
            "CREATE TABLE IF NOT EXISTS {occurrences} (
            namespace VARCHAR(128) NOT NULL,
            schedule_id VARCHAR(32) NOT NULL,
            incarnation VARCHAR(32) NOT NULL,
            format_version BIGINT NOT NULL,
            scheduled_at BIGINT NOT NULL,
            task_id VARCHAR(32) NOT NULL,
            task_incarnation VARCHAR(32) NOT NULL,
            {audit},
            PRIMARY KEY (namespace, schedule_id, incarnation, scheduled_at),
            UNIQUE (namespace, task_id)
        ){options}"
        ))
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
