//! SQL 账本存储只读查询实现：冷账户、冷单与单调事件流拉取。

use kxed_plugins::seaorm::sea_orm::{ConnectionTrait, DatabaseConnection, QueryResult};

use crate::core::{Account, CommittedBatch, StoredTransfer, TombstoneRecord, Transfer};

use super::super::error::StoreError;
use super::super::types::{ColdTransferLookup, LedgerCommitEvent};
use super::codec::{
    decode_pending_state, decode_postcard, decode_status, decode_u128, encode_u128, from_i64,
    map_db_err, sql_stmt, to_i64,
};
use super::tables::LedgerTables;

pub(super) async fn load_account(
    db: &DatabaseConnection,
    tables: &LedgerTables,
    group_id: &str,
    account_id: u128,
) -> Result<Option<Account>, StoreError> {
    let backend = db.get_database_backend();
    let accounts = &tables.accounts;
    let Some(row) = db
        .query_one_raw(sql_stmt(
            backend,
            &format!("SELECT payload FROM {accounts} WHERE group_id = ? AND account_id = ?"),
            vec![group_id.into(), encode_u128(account_id).into()],
        ))
        .await
        .map_err(map_db_err)?
    else {
        return Ok(None);
    };
    let blob = row.try_get::<Vec<u8>>("", "payload").map_err(map_db_err)?;
    Ok(Some(decode_postcard(&blob)?))
}

pub(super) async fn load_transfer(
    db: &DatabaseConnection,
    tables: &LedgerTables,
    group_id: &str,
    transfer_id: u128,
) -> Result<ColdTransferLookup, StoreError> {
    let backend = db.get_database_backend();
    let transfers = &tables.transfers;
    let tombstones = &tables.tombstones;
    let tx_id_hex = encode_u128(transfer_id);

    let tx_row = db
        .query_one_raw(sql_stmt(
            backend,
            &format!(
                "SELECT effective_amount, status, pending_state, expires_at_ms, voided, refunded_amount, payload FROM {transfers} WHERE group_id = ? AND transfer_id = ?"
            ),
            vec![group_id.into(), tx_id_hex.clone().into()],
        ))
        .await
        .map_err(map_db_err)?;

    let (transfer, refunded_amount, pending_state) = if let Some(row) = tx_row {
        let effective_raw = row
            .try_get::<String>("", "effective_amount")
            .map_err(map_db_err)?;
        let status_code = row.try_get::<i16>("", "status").map_err(map_db_err)?;
        let pending_code = row
            .try_get::<i16>("", "pending_state")
            .map_err(map_db_err)?;
        let expires_at_ms = row
            .try_get::<Option<i64>>("", "expires_at_ms")
            .map_err(map_db_err)?;
        let voided = row.try_get::<i16>("", "voided").map_err(map_db_err)? != 0;
        let refunded_raw = row
            .try_get::<String>("", "refunded_amount")
            .map_err(map_db_err)?;
        let payload = row.try_get::<Vec<u8>>("", "payload").map_err(map_db_err)?;

        let tx: Transfer = decode_postcard(&payload)?;
        let status = decode_status(status_code, expires_at_ms)?;
        let pending = decode_pending_state(pending_code, expires_at_ms)?;
        let stored = StoredTransfer {
            transfer: tx,
            effective_amount: decode_u128(&effective_raw)?,
            status,
            pending_state: pending,
            voided,
        };
        (Some(stored), decode_u128(&refunded_raw)?, Some(pending))
    } else {
        (None, 0, None)
    };

    let tomb_row = db
        .query_one_raw(sql_stmt(
            backend,
            &format!(
                "SELECT void_transfer_id, timestamp_ms FROM {tombstones} WHERE group_id = ? AND target_transfer_id = ?"
            ),
            vec![group_id.into(), tx_id_hex.into()],
        ))
        .await
        .map_err(map_db_err)?;
    let tombstone = if let Some(row) = tomb_row {
        let void_raw = row
            .try_get::<String>("", "void_transfer_id")
            .map_err(map_db_err)?;
        let ts = from_i64(row.try_get::<i64>("", "timestamp_ms").map_err(map_db_err)?)?;
        Some(TombstoneRecord {
            target_transfer_id: transfer_id,
            void_transfer_id: decode_u128(&void_raw)?,
            timestamp_ms: ts,
        })
    } else {
        None
    };

    Ok(ColdTransferLookup {
        transfer,
        refunded_amount,
        pending_state,
        tombstone,
    })
}

pub(super) async fn load_events_since(
    db: &DatabaseConnection,
    tables: &LedgerTables,
    group_id: &str,
    after_seq: u64,
    limit: usize,
) -> Result<Vec<LedgerCommitEvent>, StoreError> {
    if limit == 0 {
        return Ok(Vec::new());
    }
    let backend = db.get_database_backend();
    let events = &tables.events;
    let limit_i64 = i64::try_from(limit).unwrap_or(i64::MAX);
    let rows = db
        .query_all_raw(sql_stmt(
            backend,
            &format!(
                "SELECT commit_seq, fence, timestamp_ms, payload FROM {events} WHERE group_id = ? AND commit_seq > ? ORDER BY commit_seq ASC LIMIT ?"
            ),
            vec![group_id.into(), to_i64(after_seq)?.into(), limit_i64.into()],
        ))
        .await
        .map_err(map_db_err)?;
    let mut events = Vec::with_capacity(rows.len());
    for row in rows {
        events.push(decode_event_row(group_id, &row)?);
    }
    Ok(events)
}

pub(super) fn decode_event_row(
    group_id: &str,
    row: &QueryResult,
) -> Result<LedgerCommitEvent, StoreError> {
    let commit_seq = from_i64(row.try_get::<i64>("", "commit_seq").map_err(map_db_err)?)?;
    let fence = from_i64(row.try_get::<i64>("", "fence").map_err(map_db_err)?)?;
    let timestamp_ms = from_i64(row.try_get::<i64>("", "timestamp_ms").map_err(map_db_err)?)?;
    let payload = row.try_get::<Vec<u8>>("", "payload").map_err(map_db_err)?;
    let batch: CommittedBatch = decode_postcard(&payload)?;
    Ok(LedgerCommitEvent {
        group_id: group_id.to_owned(),
        commit_seq,
        fence,
        timestamp_ms,
        batch,
    })
}
