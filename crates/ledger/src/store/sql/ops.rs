//! SQL 账本存储核心写事务实现：分片认领、原子批提交与检查点快照更新。

use kxed_plugins::seaorm::sea_orm::{
    ConnectionTrait, DatabaseConnection, DbBackend, TransactionTrait, Value,
};

use crate::core::{CommittedBatch, PendingState, TransferStatus};

use super::super::error::StoreError;
use super::super::state::stored_from_committed;
use super::super::types::{CommitReceipt, GroupSnapshot, GroupState};
use super::codec::{
    decode_postcard, encode_pending_state, encode_postcard, encode_status, encode_u128, from_i64,
    map_db_err, sql_stmt, to_i64,
};
use super::query::decode_event_row;
use super::tables::LedgerTables;

pub(super) async fn claim_group(
    db: &DatabaseConnection,
    tables: &LedgerTables,
    group_id: &str,
    fence: u64,
) -> Result<GroupState, StoreError> {
    let backend = db.get_database_backend();
    let groups = &tables.groups;
    let events = &tables.events;
    let fence_i64 = to_i64(fence)?;
    let txn = db.begin().await.map_err(map_db_err)?;

    let insert = sql_stmt(
        backend,
        &format!(
            "INSERT INTO {groups} (group_id, fence, commit_seq, snapshot_seq, snapshot_blob, updated_at_ms) VALUES (?, ?, 0, 0, NULL, 0) ON CONFLICT (group_id) DO NOTHING"
        ),
        vec![group_id.into(), fence_i64.into()],
    );
    txn.execute_raw(insert).await.map_err(map_db_err)?;

    let update = sql_stmt(
        backend,
        &format!("UPDATE {groups} SET fence = ? WHERE group_id = ? AND fence <= ?"),
        vec![fence_i64.into(), group_id.into(), fence_i64.into()],
    );
    let res = txn.execute_raw(update).await.map_err(map_db_err)?;
    if res.rows_affected() == 0 {
        let actual_fence = fetch_group_fence(&txn, backend, tables, group_id).await?;
        txn.rollback().await.map_err(map_db_err)?;
        return Err(StoreError::FenceStale {
            expected: actual_fence.unwrap_or(1),
            actual: fence,
        });
    }

    let row = txn
        .query_one_raw(sql_stmt(
            backend,
            &format!(
                "SELECT commit_seq, snapshot_seq, snapshot_blob FROM {groups} WHERE group_id = ?"
            ),
            vec![group_id.into()],
        ))
        .await
        .map_err(map_db_err)?
        .ok_or_else(|| StoreError::Corrupted(format!("group '{group_id}' disappeared")))?;

    let commit_seq = from_i64(row.try_get::<i64>("", "commit_seq").map_err(map_db_err)?)?;
    let snapshot_seq = from_i64(row.try_get::<i64>("", "snapshot_seq").map_err(map_db_err)?)?;
    let snapshot_blob = row
        .try_get::<Option<Vec<u8>>>("", "snapshot_blob")
        .map_err(map_db_err)?;
    let snapshot = snapshot_blob
        .as_deref()
        .map(decode_postcard::<GroupSnapshot>)
        .transpose()?;

    let event_rows = txn
        .query_all_raw(sql_stmt(
            backend,
            &format!(
                "SELECT commit_seq, fence, timestamp_ms, payload FROM {events} WHERE group_id = ? AND commit_seq > ? ORDER BY commit_seq ASC"
            ),
            vec![group_id.into(), to_i64(snapshot_seq)?.into()],
        ))
        .await
        .map_err(map_db_err)?;

    let mut tail_events = Vec::with_capacity(event_rows.len());
    for ev_row in event_rows {
        tail_events.push(decode_event_row(group_id, &ev_row)?);
    }

    txn.commit().await.map_err(map_db_err)?;
    Ok(GroupState {
        group_id: group_id.to_owned(),
        fence,
        commit_seq,
        snapshot,
        tail_events,
    })
}

pub(super) async fn commit_batch(
    db: &DatabaseConnection,
    tables: &LedgerTables,
    group_id: &str,
    fence: u64,
    batch: &CommittedBatch,
) -> Result<CommitReceipt, StoreError> {
    let backend = db.get_database_backend();
    let groups = &tables.groups;
    let accounts = &tables.accounts;
    let events = &tables.events;
    let transfers = &tables.transfers;
    let tombstones = &tables.tombstones;
    let fence_i64 = to_i64(fence)?;
    let ts_i64 = to_i64(batch.timestamp_ms)?;
    let txn = db.begin().await.map_err(map_db_err)?;

    let bump = sql_stmt(
        backend,
        &format!(
            "UPDATE {groups} SET commit_seq = commit_seq + 1, updated_at_ms = ? WHERE group_id = ? AND fence = ?"
        ),
        vec![ts_i64.into(), group_id.into(), fence_i64.into()],
    );
    let res = txn.execute_raw(bump).await.map_err(map_db_err)?;
    if res.rows_affected() == 0 {
        let actual_fence = fetch_group_fence(&txn, backend, tables, group_id).await?;
        txn.rollback().await.map_err(map_db_err)?;
        return Err(StoreError::FenceStale {
            expected: actual_fence.unwrap_or(1),
            actual: fence,
        });
    }

    let seq_row = txn
        .query_one_raw(sql_stmt(
            backend,
            &format!("SELECT commit_seq FROM {groups} WHERE group_id = ?"),
            vec![group_id.into()],
        ))
        .await
        .map_err(map_db_err)?
        .ok_or_else(|| StoreError::Corrupted(format!("group '{group_id}' disappeared")))?;
    let commit_seq = from_i64(
        seq_row
            .try_get::<i64>("", "commit_seq")
            .map_err(map_db_err)?,
    )?;
    let seq_i64 = to_i64(commit_seq)?;

    let batch_blob = encode_postcard(batch)?;
    txn.execute_raw(sql_stmt(
        backend,
        &format!(
            "INSERT INTO {events} (group_id, commit_seq, fence, timestamp_ms, payload) VALUES (?, ?, ?, ?, ?) ON CONFLICT (group_id, commit_seq) DO NOTHING"
        ),
        vec![
            group_id.into(),
            seq_i64.into(),
            fence_i64.into(),
            ts_i64.into(),
            batch_blob.into(),
        ],
    ))
    .await
    .map_err(map_db_err)?;

    for acc in &batch.accounts {
        let acc_blob = encode_postcard(acc)?;
        txn.execute_raw(sql_stmt(
            backend,
            &format!(
                "INSERT INTO {accounts} (group_id, account_id, ledger, code, flags, payload) VALUES (?, ?, ?, ?, ?, ?) ON CONFLICT (group_id, account_id) DO UPDATE SET ledger = excluded.ledger, code = excluded.code, flags = excluded.flags, payload = excluded.payload"
            ),
            vec![
                group_id.into(),
                encode_u128(acc.id).into(),
                (acc.ledger as i64).into(),
                i32::from(acc.code).into(),
                (acc.flags.bits() as i64).into(),
                acc_blob.into(),
            ],
        ))
        .await
        .map_err(map_db_err)?;
    }

    let mut committed_transfer_ids = Vec::with_capacity(batch.transfers.len());
    let zero_u128 = encode_u128(0);
    for item in &batch.transfers {
        let stored = stored_from_committed(item);
        let (status_code, expires_at_ms) = encode_status(stored.status)?;
        let pending_code = encode_pending_state(stored.pending_state);
        let tx_blob = encode_postcard(&stored.transfer)?;

        // 批内逐条 ON CONFLICT DO NOTHING，历史重复单静默跳过，绝不连坐回滚同批其余新流水。
        let insert = sql_stmt(
            backend,
            &format!(
                "INSERT INTO {transfers} (group_id, transfer_id, commit_seq, effective_amount, status, pending_state, expires_at_ms, voided, refunded_amount, payload) VALUES (?, ?, ?, ?, ?, ?, ?, 0, ?, ?) ON CONFLICT (group_id, transfer_id) DO NOTHING"
            ),
            vec![
                group_id.into(),
                encode_u128(stored.transfer.id).into(),
                seq_i64.into(),
                encode_u128(stored.effective_amount).into(),
                status_code.into(),
                pending_code.into(),
                expires_at_ms.into(),
                zero_u128.clone().into(),
                tx_blob.into(),
            ],
        );
        let inserted = txn.execute_raw(insert).await.map_err(map_db_err)?;
        if inserted.rows_affected() == 1 {
            committed_transfer_ids.push(stored.transfer.id);
            if stored.status == TransferStatus::VoidedOriginal && stored.transfer.pending_id != 0 {
                txn.execute_raw(sql_stmt(
                    backend,
                    &format!(
                        "UPDATE {transfers} SET voided = 1 WHERE group_id = ? AND transfer_id = ?"
                    ),
                    vec![group_id.into(), encode_u128(stored.transfer.pending_id).into()],
                ))
                .await
                .map_err(map_db_err)?;
            }
        }
    }

    for tomb in &batch.tombstones {
        txn.execute_raw(sql_stmt(
            backend,
            &format!(
                "INSERT INTO {tombstones} (group_id, target_transfer_id, void_transfer_id, timestamp_ms) VALUES (?, ?, ?, ?) ON CONFLICT (group_id, target_transfer_id) DO NOTHING"
            ),
            vec![
                group_id.into(),
                encode_u128(tomb.target_transfer_id).into(),
                encode_u128(tomb.void_transfer_id).into(),
                to_i64(tomb.timestamp_ms)?.into(),
            ],
        ))
        .await
        .map_err(map_db_err)?;
    }

    for delta in &batch.refund_deltas {
        let total_hex = encode_u128(delta.refunded_total);
        txn.execute_raw(sql_stmt(
            backend,
            &format!(
                "UPDATE {transfers} SET refunded_amount = ? WHERE group_id = ? AND transfer_id = ? AND refunded_amount < ?"
            ),
            vec![
                total_hex.clone().into(),
                group_id.into(),
                encode_u128(delta.original_transfer_id).into(),
                total_hex.into(),
            ],
        ))
        .await
        .map_err(map_db_err)?;
    }

    for resolved in &batch.resolved_pendings {
        let next_state = encode_pending_state(if resolved.posted {
            PendingState::Posted
        } else {
            PendingState::Voided
        });
        txn.execute_raw(sql_stmt(
            backend,
            &format!(
                "UPDATE {transfers} SET pending_state = ? WHERE group_id = ? AND transfer_id = ?"
            ),
            vec![
                next_state.into(),
                group_id.into(),
                encode_u128(resolved.pending_transfer_id).into(),
            ],
        ))
        .await
        .map_err(map_db_err)?;
    }

    txn.commit().await.map_err(map_db_err)?;
    Ok(CommitReceipt {
        commit_seq,
        committed_transfer_ids,
    })
}

pub(super) async fn save_snapshot(
    db: &DatabaseConnection,
    tables: &LedgerTables,
    group_id: &str,
    fence: u64,
    snapshot: &GroupSnapshot,
) -> Result<(), StoreError> {
    let backend = db.get_database_backend();
    let groups = &tables.groups;
    let blob = encode_postcard(snapshot)?;
    let txn = db.begin().await.map_err(map_db_err)?;
    let Some(row) = txn
        .query_one_raw(sql_stmt(
            backend,
            &format!("SELECT fence, commit_seq, snapshot_seq FROM {groups} WHERE group_id = ?"),
            vec![group_id.into()],
        ))
        .await
        .map_err(map_db_err)?
    else {
        txn.rollback().await.map_err(map_db_err)?;
        return Err(StoreError::FenceStale {
            expected: 1,
            actual: fence,
        });
    };
    let actual_fence = from_i64(row.try_get::<i64>("", "fence").map_err(map_db_err)?)?;
    if actual_fence != fence {
        txn.rollback().await.map_err(map_db_err)?;
        return Err(StoreError::FenceStale {
            expected: actual_fence,
            actual: fence,
        });
    }
    let commit_seq = from_i64(row.try_get::<i64>("", "commit_seq").map_err(map_db_err)?)?;
    let current_snap = from_i64(row.try_get::<i64>("", "snapshot_seq").map_err(map_db_err)?)?;
    if snapshot.commit_seq < current_snap || snapshot.commit_seq > commit_seq {
        txn.rollback().await.map_err(map_db_err)?;
        return Err(StoreError::Conflict(format!(
            "invalid snapshot commit_seq {}: expected in {current_snap}..={commit_seq}",
            snapshot.commit_seq
        )));
    }
    txn.execute_raw(sql_stmt(
        backend,
        &format!(
            "UPDATE {groups} SET snapshot_seq = ?, snapshot_blob = ?, updated_at_ms = ? WHERE group_id = ? AND fence = ?"
        ),
        vec![
            to_i64(snapshot.commit_seq)?.into(),
            Value::Bytes(Some(blob)),
            to_i64(snapshot.timestamp_ms)?.into(),
            group_id.into(),
            to_i64(fence)?.into(),
        ],
    ))
    .await
    .map_err(map_db_err)?;
    txn.commit().await.map_err(map_db_err)
}

async fn fetch_group_fence(
    conn: &impl ConnectionTrait,
    backend: DbBackend,
    tables: &LedgerTables,
    group_id: &str,
) -> Result<Option<u64>, StoreError> {
    let groups = &tables.groups;
    let Some(row) = conn
        .query_one_raw(sql_stmt(
            backend,
            &format!("SELECT fence FROM {groups} WHERE group_id = ?"),
            vec![group_id.into()],
        ))
        .await
        .map_err(map_db_err)?
    else {
        return Ok(None);
    };
    Ok(Some(from_i64(
        row.try_get::<i64>("", "fence").map_err(map_db_err)?,
    )?))
}
