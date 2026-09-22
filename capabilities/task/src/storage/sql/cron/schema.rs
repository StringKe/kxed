use super::TaskStoreError;
use sea_orm::{ConnectionTrait, DatabaseConnection, DbBackend};

pub(in crate::storage::sql) async fn migrate(
    database: &DatabaseConnection,
) -> Result<(), TaskStoreError> {
    let backend = super::super::backend(database)?;
    let binary = match backend {
        DbBackend::Postgres => "BYTEA",
        DbBackend::MySql => "LONGBLOB",
        DbBackend::Sqlite => "BLOB",
        _ => return Err(TaskStoreError::UnsupportedBackend),
    };
    let indexes = if backend == DbBackend::MySql {
        ", INDEX kxed_cron_due (namespace, state, next_due, id), INDEX kxed_cron_expiry (namespace, state, expires, id)"
    } else {
        ""
    };
    let options = if backend == DbBackend::MySql {
        " ENGINE=InnoDB DEFAULT CHARSET=utf8mb4 COLLATE=utf8mb4_bin"
    } else {
        ""
    };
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
            PRIMARY KEY (namespace, id){indexes}
        ){options}"
        ))
        .await
        .map_err(|_| TaskStoreError::Unavailable)?;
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
            PRIMARY KEY (namespace, schedule_id, incarnation, scheduled_at),
            UNIQUE (namespace, task_id)
        ){options}"
        ))
        .await
        .map_err(|_| TaskStoreError::Unavailable)?;
    if backend != DbBackend::MySql {
        for (name, column) in [("due", "next_due"), ("expiry", "expires")] {
            database.execute_unprepared(&format!("CREATE INDEX IF NOT EXISTS kxed_cron_{name} ON kxed_cron_schedules (namespace, state, {column}, id)")).await.map_err(|_| TaskStoreError::Unavailable)?;
        }
    }
    Ok(())
}
