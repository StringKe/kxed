use super::unavailable;
use crate::seaorm::lock_for_ddl_named;
use crate::seaorm::sql::indexes::{self, Index};
use crate::seaorm::sql::MYSQL_OPTIONS;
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
    let indexes = [
        Index::new(records, tables.records_expiry_index(), "expires_at"),
        Index::new(leases, tables.leases_expiry_index(), "expires_unix_ms"),
    ];
    let probe_records = format!("SELECT id, bytes, expires_at FROM {records} WHERE 1 = 0");
    let probe_leases = format!("SELECT id, owner, expires_unix_ms FROM {leases} WHERE 1 = 0");
    let probes = [probe_records.as_str(), probe_leases.as_str()];
    if indexes::current(database, &probes, &indexes)
        .await
        .map_err(unavailable)?
    {
        return Ok(());
    }
    let backend = database.get_database_backend();
    if backend != DbBackend::Postgres {
        return create(database, backend, tables, &indexes).await;
    }
    // PostgreSQL 并发执行 CREATE IF NOT EXISTS 仍可能触发系统目录唯一约束冲突，需先取全局 DDL 锁。
    let transaction = database.begin().await.map_err(unavailable)?;
    let lock_name = format!("session:{records}");
    lock_for_ddl_named(&transaction, &lock_name)
        .await
        .map_err(unavailable)?;
    create(&transaction, backend, tables, &indexes).await?;
    transaction.commit().await.map_err(unavailable)
}

/// MySQL `BLOB` 上限仅 64 KiB，使用 `MEDIUMBLOB`（16 MiB）承载最高 1 MiB 的 `session.max_record_bytes`。
async fn create(
    database: &impl ConnectionTrait,
    backend: DbBackend,
    tables: &SessionTables,
    indexes: &[Index<'_>; 2],
) -> session_store::Result<()> {
    let records = &tables.records;
    let leases = &tables.leases;
    let (blob, options, expiry, lease_expiry) = match backend {
        DbBackend::MySql => (
            "MEDIUMBLOB",
            MYSQL_OPTIONS,
            indexes[0].inline(),
            indexes[1].inline(),
        ),
        DbBackend::Postgres => ("BYTEA", "", String::new(), String::new()),
        _ => ("BLOB", "", String::new(), String::new()),
    };
    let statements = [
        format!("CREATE TABLE IF NOT EXISTS {records} (
            id VARCHAR(64) NOT NULL PRIMARY KEY, bytes {blob} NOT NULL, expires_at BIGINT NOT NULL{expiry}
        ){options}"),
        format!("CREATE TABLE IF NOT EXISTS {leases} (
            id VARCHAR(64) NOT NULL PRIMARY KEY, owner VARCHAR(32) NOT NULL, expires_unix_ms BIGINT NOT NULL{lease_expiry}
        ){options}"),
    ];
    crate::seaorm::sql::execute_statements(database, &statements)
        .await
        .map_err(unavailable)?;
    indexes::ensure(database, indexes)
        .await
        .map_err(unavailable)
}
