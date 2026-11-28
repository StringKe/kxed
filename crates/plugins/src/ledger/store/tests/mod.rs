//! 账本持久化存储测试套件：通用夹具与 `MemoryLedgerStore` 全链路验证。

#[cfg(feature = "ledger-sql")]
mod sql;
mod wal;

use std::sync::Arc;

use kxed_core::{AppErr, StatusCode};

use crate::ledger::core::{
    Account, AccountFlags, CommittedBatch, CommittedTransfer, PendingState, RefundDelta,
    ResolvedPending, StoredTransfer, TombstoneRecord, Transfer, TransferFlags, TransferStatus,
};

use super::{GroupSnapshot, LedgerStore, MemoryLedgerStore, StoreError};

pub(super) fn sample_account(id: u128, posted_credit: u128, posted_debit: u128) -> Account {
    let mut acc = Account::new(id, 1, 100, AccountFlags::DEBITS_MUST_NOT_EXCEED_CREDITS);
    acc.credits_posted = posted_credit;
    acc.debits_posted = posted_debit;
    acc.timestamp = 1_000;
    acc
}

pub(super) fn sample_transfer(
    id: u128,
    debit: u128,
    credit: u128,
    amount: u128,
    flags: TransferFlags,
) -> Transfer {
    let mut tx = Transfer::new(id, debit, credit, amount, 1, 10, flags);
    tx.timestamp = 2_000;
    tx
}

pub(super) fn sample_committed(
    id: u128,
    amount: u128,
    status: TransferStatus,
) -> CommittedTransfer {
    CommittedTransfer {
        transfer: sample_transfer(id, 1, 2, amount, TransferFlags::NONE),
        effective_amount: amount,
        status,
    }
}

#[tokio::test]
async fn memory_store_fence_dedup_cold_lookup_and_snapshot() {
    let store: Arc<dyn LedgerStore> = Arc::new(MemoryLedgerStore::new());
    let group = "shard-alpha";

    // 未 claim 前提交必须被拦截。
    let err = store
        .commit_batch(group, 1, &CommittedBatch::default())
        .await
        .unwrap_err();
    assert!(matches!(err, StoreError::FenceStale { .. }));

    let state = store.claim_group(group, 5).await.unwrap();
    assert_eq!(state.fence, 5);
    assert_eq!(state.commit_seq, 0);
    assert!(state.tail_events.is_empty());

    // 过期 fence 认领必须失败。
    let stale = store.claim_group(group, 4).await.unwrap_err();
    assert_eq!(
        stale,
        StoreError::FenceStale {
            expected: 5,
            actual: 4
        }
    );

    let batch1 = CommittedBatch {
        timestamp_ms: 100,
        accounts: vec![sample_account(1, 500, 100), sample_account(2, 100, 0)],
        transfers: vec![
            sample_committed(10, 100, TransferStatus::Posted),
            sample_committed(
                11,
                50,
                TransferStatus::Pending {
                    expires_at_ms: Some(9_999),
                },
            ),
        ],
        tombstones: vec![TombstoneRecord {
            target_transfer_id: 99,
            void_transfer_id: 199,
            timestamp_ms: 100,
        }],
        refund_deltas: Vec::new(),
        resolved_pendings: Vec::new(),
    };
    let receipt1 = store.commit_batch(group, 5, &batch1).await.unwrap();
    assert_eq!(receipt1.commit_seq, 1);
    assert_eq!(receipt1.committed_transfer_ids, vec![10, 11]);

    // 批内含重复流水 10 与新流水 12：仅 12 落盘，不连坐失败；同时更新退款与预留核销。
    let batch2 = CommittedBatch {
        timestamp_ms: 200,
        accounts: vec![sample_account(1, 500, 140)],
        transfers: vec![
            sample_committed(10, 100, TransferStatus::Posted),
            sample_committed(12, 40, TransferStatus::Refunded),
        ],
        tombstones: Vec::new(),
        refund_deltas: vec![RefundDelta {
            original_transfer_id: 10,
            refunded_total: 40,
        }],
        resolved_pendings: vec![ResolvedPending {
            pending_transfer_id: 11,
            resolver_transfer_id: 13,
            posted: true,
            effective_amount: 50,
        }],
    };
    let receipt2 = store.commit_batch(group, 5, &batch2).await.unwrap();
    assert_eq!(receipt2.commit_seq, 2);
    assert_eq!(receipt2.committed_transfer_ids, vec![12]);

    // 冷账户与冷单回查。
    let acc1 = store.load_account(group, 1).await.unwrap().unwrap();
    assert_eq!(acc1.debits_posted, 140);

    let cold10 = store.load_transfer(group, 10).await.unwrap();
    assert_eq!(cold10.transfer.unwrap().effective_amount, 100);
    assert_eq!(cold10.refunded_amount, 40);
    assert!(!cold10.has_tombstone());

    let cold11 = store.load_transfer(group, 11).await.unwrap();
    assert_eq!(cold11.pending_state, Some(PendingState::Posted));

    let cold99 = store.load_transfer(group, 99).await.unwrap();
    assert!(cold99.transfer.is_none());
    assert!(cold99.has_tombstone());

    // 事件流分页拉取。
    let ev_page = store.load_events_since(group, 0, 1).await.unwrap();
    assert_eq!(ev_page.len(), 1);
    assert_eq!(ev_page[0].commit_seq, 1);
    let ev_rest = store.load_events_since(group, 1, 10).await.unwrap();
    assert_eq!(ev_rest.len(), 1);
    assert_eq!(ev_rest[0].commit_seq, 2);

    // 保存检查点快照后重新认领，应返回快照且清空已覆盖的旧尾部事件。
    let snap = GroupSnapshot {
        group_id: group.to_owned(),
        commit_seq: 2,
        timestamp_ms: 200,
        accounts: vec![acc1],
        transfers: vec![StoredTransfer {
            transfer: batch1.transfers[0].transfer,
            effective_amount: 100,
            status: TransferStatus::Posted,
            pending_state: PendingState::NotPending,
            voided: false,
        }],
        tombstones: batch1.tombstones.clone(),
        refunded_totals: batch2.refund_deltas.clone(),
    };
    store.save_snapshot(group, 5, &snap).await.unwrap();

    // 回退快照或超前快照均必须被拒绝。
    let mut regressed = snap.clone();
    regressed.commit_seq = 1;
    assert!(matches!(
        store.save_snapshot(group, 5, &regressed).await,
        Err(StoreError::Conflict(_))
    ));
    let mut ahead = snap.clone();
    ahead.commit_seq = 99;
    assert!(matches!(
        store.save_snapshot(group, 5, &ahead).await,
        Err(StoreError::Conflict(_))
    ));

    let reclaimed = store.claim_group(group, 6).await.unwrap();
    assert_eq!(reclaimed.fence, 6);
    assert_eq!(reclaimed.commit_seq, 2);
    assert_eq!(reclaimed.snapshot, Some(snap));
    assert!(reclaimed.tail_events.is_empty());
}

#[test]
fn store_error_maps_to_expected_app_err() {
    let stale: AppErr = StoreError::FenceStale {
        expected: 9,
        actual: 3,
    }
    .into();
    assert_eq!(stale.status(), StatusCode::CONFLICT);
    assert_eq!(stale.code(), Some("ledger_fence_stale"));

    let unavailable: AppErr = StoreError::Unavailable("db down".to_owned()).into();
    assert_eq!(unavailable.status(), StatusCode::SERVICE_UNAVAILABLE);
    assert_eq!(unavailable.code(), Some("ledger_store_unavailable"));

    let corrupted: AppErr = StoreError::Corrupted("bad checksum".to_owned()).into();
    assert_eq!(corrupted.status(), StatusCode::INTERNAL_SERVER_ERROR);
    assert_eq!(corrupted.code(), Some("ledger_store_internal"));
}
