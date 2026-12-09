//! SQL 账本存储幂等建表脚本，兼容 SQLite 与 PostgreSQL。

use kxed_plugins::seaorm::sea_orm::{
    ConnectionTrait, DatabaseConnection, DbBackend, TransactionTrait,
};
use kxed_plugins::seaorm::{lock_for_ddl_named, schema_current};

use super::super::error::StoreError;
use super::codec::map_db_err;
use super::tables::LedgerTables;

/// 幂等创建账本所需的 5 张核心表与索引；PostgreSQL 下通过 advisory lock 串行化 DDL。
pub(super) async fn ensure_schema(
    database: &DatabaseConnection,
    tables: &LedgerTables,
) -> Result<(), StoreError> {
    tables
        .validate()
        .map_err(|err| StoreError::Unavailable(err.to_string()))?;
    let groups = &tables.groups;
    let accounts = &tables.accounts;
    let events = &tables.events;
    let transfers = &tables.transfers;
    let tombstones = &tables.tombstones;
    let probes = [
        format!(
            "SELECT group_id, fence, commit_seq, snapshot_seq, snapshot_blob, updated_at_ms FROM {groups} WHERE 1 = 0"
        ),
        format!(
            "SELECT group_id, account_id, ledger, code, flags, payload FROM {accounts} WHERE 1 = 0"
        ),
        format!(
            "SELECT group_id, commit_seq, fence, timestamp_ms, payload FROM {events} WHERE 1 = 0"
        ),
        format!(
            "SELECT group_id, transfer_id, commit_seq, effective_amount, status, pending_state, expires_at_ms, voided, refunded_amount, payload FROM {transfers} WHERE 1 = 0"
        ),
        format!(
            "SELECT group_id, target_transfer_id, void_transfer_id, timestamp_ms FROM {tombstones} WHERE 1 = 0"
        ),
    ];
    let index_name = tables.events_group_seq_index();
    let indexes = [index_name.as_str()];
    if schema_current(database, &probes, &indexes)
        .await
        .map_err(map_db_err)?
    {
        return Ok(());
    }

    let backend = database.get_database_backend();
    if backend != DbBackend::Postgres {
        return create_tables(database, backend, tables).await;
    }

    let txn = database.begin().await.map_err(map_db_err)?;
    let lock_name = format!("ledger:{groups}");
    lock_for_ddl_named(&txn, &lock_name)
        .await
        .map_err(map_db_err)?;
    create_tables(&txn, backend, tables).await?;
    txn.commit().await.map_err(map_db_err)
}

async fn create_tables(
    conn: &impl ConnectionTrait,
    backend: DbBackend,
    tables: &LedgerTables,
) -> Result<(), StoreError> {
    let blob = if backend == DbBackend::Postgres {
        "BYTEA"
    } else {
        "BLOB"
    };
    let groups = &tables.groups;
    let accounts = &tables.accounts;
    let events = &tables.events;
    let transfers = &tables.transfers;
    let tombstones = &tables.tombstones;
    let events_idx = tables.events_group_seq_index();

    let statements = [
        format!(
            "CREATE TABLE IF NOT EXISTS {groups} (
    group_id VARCHAR(128) NOT NULL PRIMARY KEY,
    fence BIGINT NOT NULL,
    commit_seq BIGINT NOT NULL,
    snapshot_seq BIGINT NOT NULL,
    snapshot_blob {blob} NULL,
    updated_at_ms BIGINT NOT NULL
)"
        ),
        format!(
            "CREATE TABLE IF NOT EXISTS {accounts} (
    group_id VARCHAR(128) NOT NULL,
    account_id VARCHAR(32) NOT NULL,
    ledger BIGINT NOT NULL,
    code INTEGER NOT NULL,
    flags BIGINT NOT NULL,
    payload {blob} NOT NULL,
    PRIMARY KEY (group_id, account_id)
)"
        ),
        format!(
            "CREATE TABLE IF NOT EXISTS {events} (
    group_id VARCHAR(128) NOT NULL,
    commit_seq BIGINT NOT NULL,
    fence BIGINT NOT NULL,
    timestamp_ms BIGINT NOT NULL,
    payload {blob} NOT NULL,
    PRIMARY KEY (group_id, commit_seq)
)"
        ),
        format!(
            "CREATE TABLE IF NOT EXISTS {transfers} (
    group_id VARCHAR(128) NOT NULL,
    transfer_id VARCHAR(32) NOT NULL,
    commit_seq BIGINT NOT NULL,
    effective_amount VARCHAR(32) NOT NULL,
    status SMALLINT NOT NULL,
    pending_state SMALLINT NOT NULL,
    expires_at_ms BIGINT NULL,
    voided SMALLINT NOT NULL,
    refunded_amount VARCHAR(32) NOT NULL,
    payload {blob} NOT NULL,
    PRIMARY KEY (group_id, transfer_id)
)"
        ),
        format!(
            "CREATE TABLE IF NOT EXISTS {tombstones} (
    group_id VARCHAR(128) NOT NULL,
    target_transfer_id VARCHAR(32) NOT NULL,
    void_transfer_id VARCHAR(32) NOT NULL,
    timestamp_ms BIGINT NOT NULL,
    PRIMARY KEY (group_id, target_transfer_id)
)"
        ),
        format!(
            "CREATE INDEX IF NOT EXISTS {events_idx} ON {events} (group_id, commit_seq)"
        ),
    ];

    for sql in statements {
        conn.execute_unprepared(&sql).await.map_err(map_db_err)?;
    }
    Ok(())
}
