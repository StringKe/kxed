//! `LocalWalStore` 持久化测试：崩溃重启恢复、尾部半写截断、过期 fence 拦截与快照压缩。

use std::fs::OpenOptions;
use std::io::Write;

use crate::ledger::core::{
    CommittedBatch, PendingState, RefundDelta, StoredTransfer, TombstoneRecord, TransferStatus,
};

use super::super::{GroupSnapshot, LedgerStore, LocalWalStore, StoreError};
use super::{sample_account, sample_committed};

#[tokio::test]
async fn wal_store_reopens_without_data_loss_and_enforces_fence() {
    let dir = tempfile::tempdir().unwrap();
    let group = "wallet/group:01";

    {
        let store = LocalWalStore::open(dir.path()).unwrap();
        let state = store.claim_group(group, 10).await.unwrap();
        assert_eq!(state.commit_seq, 0);

        let batch = CommittedBatch {
            timestamp_ms: 500,
            accounts: vec![sample_account(1, 1_000, 250)],
            transfers: vec![sample_committed(101, 250, TransferStatus::Posted)],
            tombstones: vec![TombstoneRecord {
                target_transfer_id: 500,
                void_transfer_id: 501,
                timestamp_ms: 500,
            }],
            refund_deltas: vec![RefundDelta {
                original_transfer_id: 101,
                refunded_total: 50,
            }],
            resolved_pendings: Vec::new(),
        };
        let receipt = store.commit_batch(group, 10, &batch).await.unwrap();
        assert_eq!(receipt.commit_seq, 1);
        assert_eq!(receipt.committed_transfer_ids, vec![101]);

        // 过期 fence 写入必须被拒绝。
        let stale = store.commit_batch(group, 9, &batch).await.unwrap_err();
        assert_eq!(
            stale,
            StoreError::FenceStale {
                expected: 10,
                actual: 9
            }
        );
    }

    // 模拟进程崩溃重启后重新打开目录。
    let reopened = LocalWalStore::open(dir.path()).unwrap();
    let stale_claim = reopened.claim_group(group, 9).await.unwrap_err();
    assert_eq!(
        stale_claim,
        StoreError::FenceStale {
            expected: 10,
            actual: 9
        }
    );

    let state = reopened.claim_group(group, 11).await.unwrap();
    assert_eq!(state.fence, 11);
    assert_eq!(state.commit_seq, 1);
    assert_eq!(state.tail_events.len(), 1);

    let acc = reopened.load_account(group, 1).await.unwrap().unwrap();
    assert_eq!(acc.debits_posted, 250);

    let cold = reopened.load_transfer(group, 101).await.unwrap();
    assert_eq!(cold.transfer.unwrap().effective_amount, 250);
    assert_eq!(cold.refunded_amount, 50);

    let tomb = reopened.load_transfer(group, 500).await.unwrap();
    assert!(tomb.has_tombstone());
}

#[tokio::test]
async fn wal_store_recovers_from_torn_tail_write() {
    let dir = tempfile::tempdir().unwrap();
    let group = "torn-tail-group";

    let wal_path = {
        let store = LocalWalStore::open(dir.path()).unwrap();
        store.claim_group(group, 1).await.unwrap();
        let batch = CommittedBatch {
            timestamp_ms: 1_000,
            accounts: vec![sample_account(7, 888, 0)],
            transfers: vec![sample_committed(77, 888, TransferStatus::Posted)],
            ..CommittedBatch::default()
        };
        store.commit_batch(group, 1, &batch).await.unwrap();
        store.wal_path_for_group(group)
    };

    let valid_len = std::fs::metadata(&wal_path).unwrap().len();
    // 模拟掉电半写：追加一个残缺帧头 + 半截载荷字节。
    {
        let mut file = OpenOptions::new().append(true).open(&wal_path).unwrap();
        file.write_all(b"KXLW\x01\x00\x02\x00\xff\x00\x00\x00partial-junk")
            .unwrap();
        file.sync_data().unwrap();
    }
    assert!(std::fs::metadata(&wal_path).unwrap().len() > valid_len);

    // 重新打开应自动截断尾部残帧且完整保留历史已落盘数据。
    let recovered = LocalWalStore::open(dir.path()).unwrap();
    assert_eq!(std::fs::metadata(&wal_path).unwrap().len(), valid_len);

    let state = recovered.claim_group(group, 2).await.unwrap();
    assert_eq!(state.commit_seq, 1);
    let cold = recovered.load_transfer(group, 77).await.unwrap();
    assert_eq!(cold.transfer.unwrap().effective_amount, 888);
}

#[tokio::test]
async fn wal_store_snapshot_compacts_wal_and_survives_restart() {
    let dir = tempfile::tempdir().unwrap();
    let group = "snap-group";

    let (wal_path, size_before) = {
        let store = LocalWalStore::open(dir.path()).unwrap();
        store.claim_group(group, 3).await.unwrap();
        for seq in 1..=10u128 {
            let batch = CommittedBatch {
                timestamp_ms: 1_000 + seq as u64,
                accounts: vec![sample_account(1, seq * 100, 0)],
                transfers: vec![sample_committed(seq, 100, TransferStatus::Posted)],
                ..CommittedBatch::default()
            };
            store.commit_batch(group, 3, &batch).await.unwrap();
        }
        let wal_path = store.wal_path_for_group(group);
        let size_before = std::fs::metadata(&wal_path).unwrap().len();

        let snap = GroupSnapshot {
            group_id: group.to_owned(),
            commit_seq: 10,
            timestamp_ms: 1_010,
            accounts: vec![sample_account(1, 1_000, 0)],
            transfers: vec![StoredTransfer {
                transfer: sample_committed(10, 100, TransferStatus::Posted).transfer,
                effective_amount: 100,
                status: TransferStatus::Posted,
                pending_state: PendingState::NotPending,
                voided: false,
            }],
            tombstones: Vec::new(),
            refunded_totals: Vec::new(),
        };
        store.save_snapshot(group, 3, &snap).await.unwrap();

        // 回退快照与超前快照均必须被拒绝且不破坏磁盘快照。
        let mut stale_snap = snap.clone();
        stale_snap.commit_seq = 5;
        assert!(matches!(
            store.save_snapshot(group, 3, &stale_snap).await,
            Err(StoreError::Conflict(_))
        ));
        let mut ahead_snap = snap.clone();
        ahead_snap.commit_seq = 99;
        assert!(matches!(
            store.save_snapshot(group, 3, &ahead_snap).await,
            Err(StoreError::Conflict(_))
        ));

        // 快照之后再追加一笔新批次（commit_seq = 11）。
        let tail_batch = CommittedBatch {
            timestamp_ms: 2_000,
            accounts: vec![sample_account(1, 1_500, 0)],
            transfers: vec![sample_committed(11, 500, TransferStatus::Posted)],
            ..CommittedBatch::default()
        };
        let receipt = store.commit_batch(group, 3, &tail_batch).await.unwrap();
        assert_eq!(receipt.commit_seq, 11);

        let size_after = std::fs::metadata(&wal_path).unwrap().len();
        assert!(size_after < size_before);
        (wal_path, size_before)
    };

    assert!(std::fs::metadata(&wal_path).unwrap().len() < size_before);

    // 重启后应恢复快照 + 仅 1 条尾部事件（seq=11），且 fence 仍为 3。
    let reopened = LocalWalStore::open(dir.path()).unwrap();
    let stale = reopened.claim_group(group, 2).await.unwrap_err();
    assert_eq!(
        stale,
        StoreError::FenceStale {
            expected: 3,
            actual: 2
        }
    );

    let state = reopened.claim_group(group, 3).await.unwrap();
    assert_eq!(state.commit_seq, 11);
    assert_eq!(state.snapshot.as_ref().unwrap().commit_seq, 10);
    assert_eq!(state.tail_events.len(), 1);
    assert_eq!(state.tail_events[0].commit_seq, 11);

    let acc = reopened.load_account(group, 1).await.unwrap().unwrap();
    assert_eq!(acc.credits_posted, 1_500);
    let tx11 = reopened.load_transfer(group, 11).await.unwrap();
    assert_eq!(tx11.transfer.unwrap().effective_amount, 500);
}
