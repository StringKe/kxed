//! `SqlLedgerStore` SQLite 实测：建表幂等、Fencing 认领、批内冲突不连坐、冷回查、事件流与快照。

use std::sync::Arc;

use crate::seaorm::sea_orm::Database;

use crate::ledger::core::{
    CommittedBatch, CommittedTransfer, PendingState, RefundDelta, ResolvedPending, StoredTransfer,
    TombstoneRecord, TransferFlags, TransferStatus,
};

use super::super::{GroupSnapshot, LedgerStore, SqlLedgerStore, StoreError};
use super::{sample_account, sample_committed, sample_transfer};

async fn memory_sqlite_store() -> SqlLedgerStore {
    let db = Database::connect("sqlite::memory:").await.unwrap();
    let store = SqlLedgerStore::new(db).unwrap();
    store.ensure_schema().await.unwrap();
    // 幂等重复建表必须通过。
    store.ensure_schema().await.unwrap();
    store
}

#[tokio::test]
async fn sql_store_claim_commit_dedup_cold_lookup_and_events() {
    let store = memory_sqlite_store().await;
    let dyn_store: Arc<dyn LedgerStore> = Arc::new(store.clone());
    let group = "sql-shard-1";

    let state = dyn_store.claim_group(group, 2).await.unwrap();
    assert_eq!(state.fence, 2);
    assert_eq!(state.commit_seq, 0);

    // 低 fence 认领必须被 WHERE fence <= ? 拦截。
    let stale = dyn_store.claim_group(group, 1).await.unwrap_err();
    assert_eq!(
        stale,
        StoreError::FenceStale {
            expected: 2,
            actual: 1
        }
    );

    let batch1 = CommittedBatch {
        timestamp_ms: 10_000,
        accounts: vec![sample_account(1, 900, 300), sample_account(2, 300, 0)],
        transfers: vec![
            sample_committed(1_001, 300, TransferStatus::Posted),
            sample_committed(
                1_002,
                120,
                TransferStatus::Pending {
                    expires_at_ms: Some(99_999),
                },
            ),
            sample_committed(1_003, 50, TransferStatus::Posted),
        ],
        tombstones: vec![TombstoneRecord {
            target_transfer_id: 9_001,
            void_transfer_id: 9_002,
            timestamp_ms: 10_000,
        }],
        refund_deltas: Vec::new(),
        resolved_pendings: Vec::new(),
    };
    let r1 = dyn_store.commit_batch(group, 2, &batch1).await.unwrap();
    assert_eq!(r1.commit_seq, 1);
    assert_eq!(r1.committed_transfer_ids, vec![1_001, 1_002, 1_003]);

    // 批内混入历史重复单 1_001 + 新冲正单 1_004（冲正 1_003）+ 退款增量 + 预留核销：
    // 1_001 由 ON CONFLICT DO NOTHING 跳过，绝不连坐回滚 1_004 与其余更新。
    let mut void_tx = sample_transfer(1_004, 2, 1, 50, TransferFlags::VOID_OR_TOMBSTONE);
    void_tx.pending_id = 1_003;
    let batch2 = CommittedBatch {
        timestamp_ms: 10_500,
        accounts: vec![sample_account(1, 950, 300)],
        transfers: vec![
            sample_committed(1_001, 300, TransferStatus::Posted),
            CommittedTransfer {
                transfer: void_tx,
                effective_amount: 50,
                status: TransferStatus::VoidedOriginal,
            },
        ],
        tombstones: Vec::new(),
        refund_deltas: vec![RefundDelta {
            original_transfer_id: 1_001,
            refunded_total: 80,
        }],
        resolved_pendings: vec![ResolvedPending {
            pending_transfer_id: 1_002,
            resolver_transfer_id: 1_005,
            posted: false,
            effective_amount: 0,
        }],
    };
    let r2 = dyn_store.commit_batch(group, 2, &batch2).await.unwrap();
    assert_eq!(r2.commit_seq, 2);
    assert_eq!(r2.committed_transfer_ids, vec![1_004]);

    // 冷账户与冷单回查。
    let acc1 = dyn_store.load_account(group, 1).await.unwrap().unwrap();
    assert_eq!(acc1.credits_posted, 950);

    let cold_1001 = dyn_store.load_transfer(group, 1_001).await.unwrap();
    assert_eq!(cold_1001.transfer.unwrap().effective_amount, 300);
    assert_eq!(cold_1001.refunded_amount, 80);

    let cold_1002 = dyn_store.load_transfer(group, 1_002).await.unwrap();
    assert_eq!(cold_1002.pending_state, Some(PendingState::Voided));

    let cold_1003 = dyn_store.load_transfer(group, 1_003).await.unwrap();
    assert!(cold_1003.transfer.unwrap().voided);

    let cold_tomb = dyn_store.load_transfer(group, 9_001).await.unwrap();
    assert!(cold_tomb.transfer.is_none());
    assert_eq!(cold_tomb.tombstone.unwrap().void_transfer_id, 9_002);

    // 事件流拉取。
    let events = dyn_store.load_events_since(group, 0, 10).await.unwrap();
    assert_eq!(events.len(), 2);
    assert_eq!(events[0].commit_seq, 1);
    assert_eq!(events[1].commit_seq, 2);

    // 检查点快照写入与新节点认领恢复。
    let snapshot = GroupSnapshot {
        group_id: group.to_owned(),
        commit_seq: 1,
        timestamp_ms: 10_000,
        accounts: vec![acc1],
        transfers: vec![StoredTransfer {
            transfer: batch1.transfers[0].transfer,
            effective_amount: 300,
            status: TransferStatus::Posted,
            pending_state: PendingState::NotPending,
            voided: false,
        }],
        tombstones: batch1.tombstones.clone(),
        refunded_totals: Vec::new(),
    };
    dyn_store.save_snapshot(group, 2, &snapshot).await.unwrap();

    // 回退快照与超前快照均必须被拦截。
    let mut regressed = snapshot.clone();
    regressed.commit_seq = 0;
    assert!(matches!(
        dyn_store.save_snapshot(group, 2, &regressed).await,
        Err(StoreError::Conflict(_))
    ));
    let mut ahead = snapshot.clone();
    ahead.commit_seq = 99;
    assert!(matches!(
        dyn_store.save_snapshot(group, 2, &ahead).await,
        Err(StoreError::Conflict(_))
    ));

    // 超出 i64::MAX 的预留超时必须显式报错，不能静默降级为永不过期。
    let overflow_expiry = CommittedBatch {
        timestamp_ms: 11_000,
        transfers: vec![sample_committed(
            1_999,
            10,
            TransferStatus::Pending {
                expires_at_ms: Some(u64::MAX),
            },
        )],
        ..CommittedBatch::default()
    };
    assert!(matches!(
        dyn_store.commit_batch(group, 2, &overflow_expiry).await,
        Err(StoreError::Conflict(_))
    ));

    let reclaimed = dyn_store.claim_group(group, 3).await.unwrap();
    assert_eq!(reclaimed.fence, 3);
    assert_eq!(reclaimed.commit_seq, 2);
    assert_eq!(reclaimed.snapshot, Some(snapshot));
    assert_eq!(reclaimed.tail_events.len(), 1);
    assert_eq!(reclaimed.tail_events[0].commit_seq, 2);

    // 旧主（fence=2）在被抢占后提交必须立即失败。
    let fenced_out = dyn_store.commit_batch(group, 2, &batch2).await.unwrap_err();
    assert_eq!(
        fenced_out,
        StoreError::FenceStale {
            expected: 3,
            actual: 2
        }
    );
}

#[tokio::test]
async fn sql_store_persists_across_file_sqlite_reopen() {
    let dir = tempfile::tempdir().unwrap();
    let file = dir.path().join("ledger.sqlite");
    let url = format!("sqlite://{}?mode=rwc", file.display());
    let group = "file-shard";

    {
        let db = Database::connect(&url).await.unwrap();
        let store = SqlLedgerStore::new(db).unwrap();
        store.ensure_schema().await.unwrap();
        store.claim_group(group, 1).await.unwrap();
        let batch = CommittedBatch {
            timestamp_ms: 42_000,
            accounts: vec![sample_account(88, 123_456, 0)],
            transfers: vec![sample_committed(888, 123_456, TransferStatus::Posted)],
            ..CommittedBatch::default()
        };
        let r = store.commit_batch(group, 1, &batch).await.unwrap();
        assert_eq!(r.commit_seq, 1);
    }

    let db = Database::connect(&url).await.unwrap();
    let store = SqlLedgerStore::new(db).unwrap();
    let state = store.claim_group(group, 2).await.unwrap();
    assert_eq!(state.commit_seq, 1);
    assert_eq!(state.tail_events.len(), 1);
    let acc = store.load_account(group, 88).await.unwrap().unwrap();
    assert_eq!(acc.credits_posted, 123_456);
}
