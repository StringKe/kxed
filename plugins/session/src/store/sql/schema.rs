use super::unavailable;
use kxed_plugin_seaorm::{lock_for_ddl, schema_current};
use sea_orm::{ConnectionTrait, DatabaseConnection, DbBackend, TransactionTrait};
use tower_sessions::session_store;

/// 表与索引齐备时仅查系统目录跳过 DDL；缺失时在 PostgreSQL 上通过带 `lock_timeout` 的事务与 advisory lock 执行建表。
pub(super) async fn migrate(database: &DatabaseConnection) -> session_store::Result<()> {
    let probes = [
        "SELECT id, bytes, expires_at FROM kxed_session_records WHERE 1 = 0",
        "SELECT id, owner, expires_unix_ms FROM kxed_session_leases WHERE 1 = 0",
    ];
    let indexes = ["kxed_session_record_expiry", "kxed_session_lease_expiry"];
    if schema_current(database, &probes, &indexes)
        .await
        .map_err(unavailable)?
    {
        return Ok(());
    }
    let backend = database.get_database_backend();
    if backend != DbBackend::Postgres {
        return create(database, backend).await;
    }
    // PostgreSQL 并发执行 CREATE IF NOT EXISTS 仍可能触发系统目录唯一约束冲突，需先取全局 DDL 锁。
    let transaction = database.begin().await.map_err(unavailable)?;
    lock_for_ddl(&transaction, (1803052388, 1936028526))
        .await
        .map_err(unavailable)?;
    create(&transaction, backend).await?;
    transaction.commit().await.map_err(unavailable)
}

/// MySQL `BLOB` 上限仅 64 KiB，使用 `MEDIUMBLOB`（16 MiB）承载最高 1 MiB 的 `session.max_record_bytes`。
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
    let leases = match backend {
        DbBackend::MySql => {
            "CREATE TABLE IF NOT EXISTS kxed_session_leases (
    id VARCHAR(64) NOT NULL PRIMARY KEY, owner VARCHAR(32) NOT NULL, expires_unix_ms BIGINT NOT NULL,
    INDEX kxed_session_lease_expiry (expires_unix_ms)
) ENGINE=InnoDB DEFAULT CHARSET=utf8mb4 COLLATE=utf8mb4_bin"
        }
        _ => {
            "CREATE TABLE IF NOT EXISTS kxed_session_leases (
    id VARCHAR(64) NOT NULL PRIMARY KEY, owner VARCHAR(32) NOT NULL, expires_unix_ms BIGINT NOT NULL
)"
        }
    };
    for statement in [table, leases] {
        database
            .execute_unprepared(statement)
            .await
            .map_err(unavailable)?;
    }
    if backend != DbBackend::MySql {
        for statement in [
            "CREATE INDEX IF NOT EXISTS kxed_session_record_expiry ON kxed_session_records (expires_at)",
            "CREATE INDEX IF NOT EXISTS kxed_session_lease_expiry ON kxed_session_leases (expires_unix_ms)",
        ] {
            database
                .execute_unprepared(statement)
                .await
                .map_err(unavailable)?;
        }
    }
    Ok(())
}
