use kxed_plugins::seaorm::sea_orm::{ConnectionTrait, DatabaseConnection, TransactionTrait, Value};

use super::super::error::StoreError;
use super::super::types::GroupSnapshot;
use super::codec::{encode_postcard, from_i64, map_db_err, sql_stmt, to_i64};
use super::tables::LedgerTables;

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
