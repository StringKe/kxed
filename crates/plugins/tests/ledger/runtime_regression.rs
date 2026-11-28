use std::sync::atomic::{AtomicU64, AtomicUsize, Ordering};
use std::sync::Arc;

use kxed_plugins::ledger::{
    Account, AccountFlags, ColdTransferLookup, CommitReceipt, CommittedBatch, CreateTransferResult,
    GroupSnapshot, GroupState, LedgerCommitEvent, LedgerOwnership, LedgerPlacement,
    LedgerRuntimeConfig, LedgerService, LedgerStore, LocalLedgerPlacement, MemoryLedgerStore,
    StoreError, StoreFuture, Transfer, TransferFlags,
};

struct CountingClaimStore {
    inner: MemoryLedgerStore,
    claims: AtomicUsize,
}

impl CountingClaimStore {
    fn new() -> Self {
        Self {
            inner: MemoryLedgerStore::new(),
            claims: AtomicUsize::new(0),
        }
    }

    fn claim_count(&self) -> usize {
        self.claims.load(Ordering::Acquire)
    }
}

impl LedgerStore for CountingClaimStore {
    fn claim_group<'a>(
        &'a self,
        group_id: &'a str,
        fence: u64,
    ) -> StoreFuture<'a, Result<GroupState, StoreError>> {
        self.claims.fetch_add(1, Ordering::AcqRel);
        self.inner.claim_group(group_id, fence)
    }

    fn commit_batch<'a>(
        &'a self,
        group_id: &'a str,
        fence: u64,
        batch: &'a CommittedBatch,
    ) -> StoreFuture<'a, Result<CommitReceipt, StoreError>> {
        self.inner.commit_batch(group_id, fence, batch)
    }

    fn load_account<'a>(
        &'a self,
        group_id: &'a str,
        account_id: u128,
    ) -> StoreFuture<'a, Result<Option<Account>, StoreError>> {
        self.inner.load_account(group_id, account_id)
    }

    fn load_transfer<'a>(
        &'a self,
        group_id: &'a str,
        transfer_id: u128,
    ) -> StoreFuture<'a, Result<ColdTransferLookup, StoreError>> {
        self.inner.load_transfer(group_id, transfer_id)
    }

    fn load_events_since<'a>(
        &'a self,
        group_id: &'a str,
        after_seq: u64,
        limit: usize,
    ) -> StoreFuture<'a, Result<Vec<LedgerCommitEvent>, StoreError>> {
        self.inner.load_events_since(group_id, after_seq, limit)
    }

    fn save_snapshot<'a>(
        &'a self,
        group_id: &'a str,
        fence: u64,
        snapshot: &'a GroupSnapshot,
    ) -> StoreFuture<'a, Result<(), StoreError>> {
        self.inner.save_snapshot(group_id, fence, snapshot)
    }
}

struct FencePlacement(AtomicU64);

impl LedgerPlacement for FencePlacement {
    fn ownership(&self, _group_id: &str) -> LedgerOwnership {
        LedgerOwnership::Owned {
            fence: self.0.load(Ordering::Acquire),
        }
    }
}

#[tokio::test]
async fn concurrent_fence_change_spawns_single_shard_actor() {
    let store = Arc::new(CountingClaimStore::new());
    let placement = Arc::new(FencePlacement(AtomicU64::new(1)));
    let service = LedgerService::new(
        store.clone(),
        placement.clone(),
        LedgerRuntimeConfig::default(),
    );
    let group = "concurrent-rebuild";

    service
        .create_accounts(
            group,
            vec![
                Account::new(1, 1, 100, AccountFlags::NONE),
                Account::new(2, 1, 101, AccountFlags::NONE),
            ],
        )
        .await
        .expect("init accounts");
    assert_eq!(store.claim_count(), 1);

    // 切高 fence 后，16 个并发写入同时进入 ensure_shard，只允许触发一次 claim_group 重建。
    placement.0.store(2, Ordering::Release);
    let mut tasks = Vec::new();
    for i in 0..16u128 {
        let svc = service.clone();
        tasks.push(tokio::spawn(async move {
            svc.create_transfers(
                group,
                vec![Transfer::new(100 + i, 1, 2, 10, 1, 10, TransferFlags::NONE)],
            )
            .await
            .expect("transfer under fence 2")
        }));
    }
    for task in tasks {
        assert_eq!(
            task.await.expect("join"),
            vec![CreateTransferResult::Ok {
                effective_amount: 10
            }]
        );
    }
    assert_eq!(store.claim_count(), 2);
    let acc2 = service
        .account(group, 2)
        .await
        .expect("acc2")
        .expect("exists");
    assert_eq!(acc2.credits_posted, 160);
    service.shutdown().await.expect("shutdown");
}

#[tokio::test]
async fn failed_linked_chain_never_merges_with_cold_retry_chain() {
    let store = Arc::new(MemoryLedgerStore::new());
    let placement = Arc::new(LocalLedgerPlacement::new());
    let service = LedgerService::new(store, placement, LedgerRuntimeConfig::default());
    let group = "chain-isolation";

    service
        .create_accounts(
            group,
            vec![
                Account::new(1, 1, 100, AccountFlags::NONE),
                Account::new(2, 1, 101, AccountFlags::DEBITS_MUST_NOT_EXCEED_CREDITS),
                Account::new(3, 1, 102, AccountFlags::NONE),
            ],
        )
        .await
        .expect("create accounts");
    service
        .create_transfers(
            group,
            vec![
                Transfer::new(10, 1, 2, 100, 1, 1, TransferFlags::NONE),
                Transfer::new(11, 2, 3, 50, 1, 1, TransferFlags::NONE),
            ],
        )
        .await
        .expect("seed");
    assert!(service.evict_hot_transfer(group, 11).await.expect("evict"));

    // 链 A（[tx0(LINKED), tx1]）因 tx1 透支失败；链 B（[tx2(LINKED), tx3(REFUND)]）引用已淘汰冷单 11。
    let tx0 = Transfer::new(20, 2, 3, 10, 1, 1, TransferFlags::LINKED);
    let tx1 = Transfer::new(21, 2, 3, 999, 1, 1, TransferFlags::NONE);
    let tx2 = Transfer::new(22, 1, 2, 5, 1, 1, TransferFlags::LINKED);
    let mut tx3 = Transfer::new(23, 3, 2, 20, 1, 2, TransferFlags::REFUND);
    tx3.pending_id = 11;

    let res = service
        .create_transfers(group, vec![tx0, tx1, tx2, tx3])
        .await
        .expect("mixed batch");
    assert_eq!(
        res,
        vec![
            CreateTransferResult::LinkedEventFailed,
            CreateTransferResult::ExceedsCredits,
            CreateTransferResult::Ok {
                effective_amount: 5
            },
            CreateTransferResult::Ok {
                effective_amount: 20
            },
        ]
    );
    // 确认链 A 的 tx0 绝对未入账：账户 3 仅在 seed 收到 50、被链 B 退款 20，净额仍为 30。
    let acc3 = service
        .account(group, 3)
        .await
        .expect("acc3")
        .expect("exists");
    assert_eq!(acc3.credits_posted, 50);
    assert_eq!(acc3.debits_posted, 20);
    service.shutdown().await.expect("shutdown");
}
