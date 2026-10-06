use super::unavailable;
use sea_orm::{ConnectionTrait, DatabaseConnection, DbBackend, TransactionTrait};
use tower_sessions::session_store;

pub(super) async fn migrate(database: &DatabaseConnection) -> session_store::Result<()> {
    let backend = database.get_database_backend();
    if backend != DbBackend::Postgres {
        return create(database, backend).await;
    }
    // PostgreSQL 的 CREATE ... IF NOT EXISTS 在并发下仍会撞上系统表唯一约束，多个进程同时启动时先取同一把锁。
    let transaction = database.begin().await.map_err(unavailable)?;
    transaction
        .execute_unprepared("SELECT pg_advisory_xact_lock(1803052388, 1936028526)")
        .await
        .map_err(unavailable)?;
    create(&transaction, backend).await?;
    transaction.commit().await.map_err(unavailable)
}

/// `max_record_bytes` 上限是 1 MiB，MySQL 用 MEDIUMBLOB（16 MiB）；BLOB 只有 64 KiB。
async fn create(database: &impl ConnectionTrait, backend: DbBackend) -> session_store::Result<()> {
    let table = match backend {
        DbBackend::MySql => {
            "CREATE TABLE IF NOT EXISTS kxed_session_records (
    id VARCHAR(64) NOT NULL PRIMARY KEY, bytes MEDIUMBLOB NOT NULL, expires_at BIGINT NOT NULL,
    INDEX kxed_session_record_expiry (expires_at)
) ENGINE=InnoDB DEFAULT CHARSET=utf8mb4 COLLATE=utf8mb4_bin"
        }
        DbBackend::Postgres => {
            "CREATE TABLE IF NOT EXISTS kxed_session_records (
    id VARCHAR(64) NOT NULL PRIMARY KEY, bytes BYTEA NOT NULL, expires_at BIGINT NOT NULL
)"
        }
        _ => {
            "CREATE TABLE IF NOT EXISTS kxed_session_records (
    id VARCHAR(64) NOT NULL PRIMARY KEY, bytes BLOB NOT NULL, expires_at BIGINT NOT NULL
)"
        }
    };
    database
        .execute_unprepared(table)
        .await
        .map_err(unavailable)?;
    if backend != DbBackend::MySql {
        database
            .execute_unprepared(
                "CREATE INDEX IF NOT EXISTS kxed_session_record_expiry ON kxed_session_records (expires_at)",
            )
            .await
            .map_err(unavailable)?;
    }
    Ok(())
}
