use super::TaskStoreError;
use crate::storage::sql::driver::{Driver, Index};
use kxed_core::audit::{audit_column_definitions, ActorIdKind};
use sea_orm::ConnectionTrait;

pub(in crate::storage::sql) async fn migrate(
    database: &impl ConnectionTrait,
    driver: &dyn Driver,
    kind: ActorIdKind,
) -> Result<(), TaskStoreError> {
    let dialect = driver.dialect();
    let binary = dialect.binary;
    let options = dialect.table_options;
    let audit = audit_column_definitions(dialect.audit, kind);
    let (indexes, statements) = driver.indexes(
        "kxed_cron_schedules",
        &[
            Index::new("kxed_cron_due", "namespace, state, next_due, id"),
            Index::new("kxed_cron_expiry", "namespace, state, expires, id"),
        ],
    );
    database
        .execute_unprepared(&format!(
            "CREATE TABLE IF NOT EXISTS kxed_cron_schedules (
            namespace VARCHAR(128) NOT NULL,
            id VARCHAR(32) NOT NULL,
            incarnation VARCHAR(32) NOT NULL,
            format_version BIGINT NOT NULL,
            kind BIGINT NOT NULL,
            identity VARCHAR(512) NOT NULL,
            version BIGINT NOT NULL,
            input {binary} NOT NULL,
            fingerprint VARCHAR(64) NOT NULL,
            first_due BIGINT NOT NULL,
            next_due BIGINT,
            state BIGINT NOT NULL,
            expires BIGINT NOT NULL,
            {audit},
            PRIMARY KEY (namespace, id){indexes}
        ){options}"
        ))
        .await
        .map_err(crate::storage::backend::unavailable)?;
    database
        .execute_unprepared(&format!(
            "CREATE TABLE IF NOT EXISTS kxed_cron_occurrences (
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
        .map_err(crate::storage::backend::unavailable)?;
    for statement in statements {
        database
            .execute_unprepared(&statement)
            .await
            .map_err(crate::storage::backend::unavailable)?;
    }
    Ok(())
}
