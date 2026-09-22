use super::TaskStoreError;
use sea_orm::{ConnectionTrait, DatabaseConnection, DbBackend};

pub(super) async fn migrate(database: &DatabaseConnection) -> Result<(), TaskStoreError> {
    let backend = super::backend(database)?;
    let binary = match backend {
        DbBackend::Postgres => "BYTEA",
        DbBackend::MySql => "LONGBLOB",
        DbBackend::Sqlite => "BLOB",
        _ => return Err(TaskStoreError::UnsupportedBackend),
    };
    let indexes = if backend == DbBackend::MySql {
        ", INDEX kxed_task_due (namespace, state, due_unix_millis, id), INDEX kxed_task_lease (namespace, state, lease_until, id), INDEX kxed_task_expiry (namespace, state, expires, id)"
    } else {
        ""
    };
    let options = if backend == DbBackend::MySql {
        " ENGINE=InnoDB DEFAULT CHARSET=utf8mb4 COLLATE=utf8mb4_bin"
    } else {
        ""
    };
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
    if backend != DbBackend::MySql {
        for (name, column) in [
            ("due", "due_unix_millis"),
            ("lease", "lease_until"),
            ("expiry", "expires"),
        ] {
            database.execute_unprepared(&format!("CREATE INDEX IF NOT EXISTS kxed_task_{name} ON kxed_task_records (namespace, state, {column}, id)")).await.map_err(|_| TaskStoreError::Unavailable)?;
        }
    }
    Ok(())
}
