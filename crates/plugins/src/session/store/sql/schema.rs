use super::unavailable;
use crate::seaorm::{lock_for_ddl_named, schema_current};
use crate::session::SessionTables;
use sea_orm::{ConnectionTrait, DatabaseConnection, DbBackend, TransactionTrait};
use tower_sessions::session_store::{self, Error};

/// 表与索引齐备时仅查系统目录跳过 DDL；缺失时在 PostgreSQL 上通过带 `lock_timeout` 的事务与 advisory lock 执行建表。
pub(super) async fn migrate(
    database: &DatabaseConnection,
    tables: &SessionTables,
) -> session_store::Result<()> {
    tables
        .validate()
        .map_err(|error| Error::Backend(error.to_string()))?;
    let records = &tables.records;
    let leases = &tables.leases;
    let records_idx = tables.records_expiry_index();
    let leases_idx = tables.leases_expiry_index();
    let probe_records = format!("SELECT id, bytes, expires_at FROM {records} WHERE 1 = 0");
    let probe_leases = format!("SELECT id, owner, expires_unix_ms FROM {leases} WHERE 1 = 0");
    let probes = [probe_records.as_str(), probe_leases.as_str()];
    let indexes = [records_idx.as_str(), leases_idx.as_str()];
    if schema_current(database, &probes, &indexes)
        .await
        .map_err(unavailable)?
    {
        return Ok(());
    }
    let backend = database.get_database_backend();
    if backend != DbBackend::Postgres {
        return create(database, backend, tables, &records_idx, &leases_idx).await;
    }
    // PostgreSQL 并发执行 CREATE IF NOT EXISTS 仍可能触发系统目录唯一约束冲突，需先取全局 DDL 锁。
    let transaction = database.begin().await.map_err(unavailable)?;
    let lock_name = format!("session:{records}");
    lock_for_ddl_named(&transaction, &lock_name)
        .await
        .map_err(unavailable)?;
    create(&transaction, backend, tables, &records_idx, &leases_idx).await?;
    transaction.commit().await.map_err(unavailable)
}

/// MySQL `BLOB` 上限仅 64 KiB，使用 `MEDIUMBLOB`（16 MiB）承载最高 1 MiB 的 `session.max_record_bytes`。
async fn create(
    database: &impl ConnectionTrait,
    backend: DbBackend,
    tables: &SessionTables,
    records_idx: &str,
    leases_idx: &str,
) -> session_store::Result<()> {
    let records = &tables.records;
    let leases = &tables.leases;
    let table_sql = match backend {
        DbBackend::MySql => format!(
            "CREATE TABLE IF NOT EXISTS {records} (\n    id VARCHAR(64) NOT NULL PRIMARY KEY, bytes MEDIUMBLOB NOT NULL, expires_at BIGINT NOT NULL,\n    INDEX {records_idx} (expires_at)\n) ENGINE=InnoDB DEFAULT CHARSET=utf8mb4 COLLATE=utf8mb4_bin"
        ),
        DbBackend::Postgres => format!(
            "CREATE TABLE IF NOT EXISTS {records} (\n    id VARCHAR(64) NOT NULL PRIMARY KEY, bytes BYTEA NOT NULL, expires_at BIGINT NOT NULL\n)"
        ),
        _ => format!(
            "CREATE TABLE IF NOT EXISTS {records} (\n    id VARCHAR(64) NOT NULL PRIMARY KEY, bytes BLOB NOT NULL, expires_at BIGINT NOT NULL\n)"
        ),
    };
    let leases_sql = match backend {
        DbBackend::MySql => format!(
            "CREATE TABLE IF NOT EXISTS {leases} (\n    id VARCHAR(64) NOT NULL PRIMARY KEY, owner VARCHAR(32) NOT NULL, expires_unix_ms BIGINT NOT NULL,\n    INDEX {leases_idx} (expires_unix_ms)\n) ENGINE=InnoDB DEFAULT CHARSET=utf8mb4 COLLATE=utf8mb4_bin"
        ),
        _ => format!(
            "CREATE TABLE IF NOT EXISTS {leases} (\n    id VARCHAR(64) NOT NULL PRIMARY KEY, owner VARCHAR(32) NOT NULL, expires_unix_ms BIGINT NOT NULL\n)"
        ),
    };
    for statement in [&table_sql, &leases_sql] {
        database
            .execute_unprepared(statement)
            .await
            .map_err(unavailable)?;
    }
    if backend != DbBackend::MySql {
        let idx_records = format!(
            "CREATE INDEX IF NOT EXISTS {records_idx} ON {records} (expires_at)"
        );
        let idx_leases = format!(
            "CREATE INDEX IF NOT EXISTS {leases_idx} ON {leases} (expires_unix_ms)"
        );
        for statement in [&idx_records, &idx_leases] {
            database
                .execute_unprepared(statement)
                .await
                .map_err(unavailable)?;
        }
    }
    Ok(())
}
