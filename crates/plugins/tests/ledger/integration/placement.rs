use std::sync::atomic::{AtomicU64, Ordering};
use std::sync::Arc;

use kxed_core::testing::PluginHarness;
use kxed_core::{ProcessLocalSurface, ProcessTopology};
use kxed_plugins::ledger::{
    AccountFlags, AppCtxLedger, CreateAccountResult, InstalledLedgerPlacement, LedgerError,
    LedgerOwnership, LedgerPlacement, LedgerPlugin, LedgerStore, MemoryLedgerStore,
};

use super::make_account;

struct SwitchablePlacement {
    mode: AtomicU64,
}

impl SwitchablePlacement {
    fn new(fence: u64) -> Self {
        Self {
            mode: AtomicU64::new(fence),
        }
    }

    fn set_foreign(&self) {
        self.mode.store(0, Ordering::Release);
    }

    fn set_fence(&self, fence: u64) {
        self.mode.store(fence, Ordering::Release);
    }
}

impl LedgerPlacement for SwitchablePlacement {
    fn ownership(&self, _group_id: &str) -> LedgerOwnership {
        match self.mode.load(Ordering::Acquire) {
            0 => LedgerOwnership::Foreign,
            fence => LedgerOwnership::Owned { fence },
        }
    }
}

#[tokio::test]
async fn cluster_topology_fail_closed_and_fence_eviction() {
    let clustered = ProcessTopology::default();
    clustered.mark_clustered();
    let denied = PluginHarness::new()
        .topology(clustered.clone())
        .plugin(LedgerPlugin::new())
        .boot()
        .await;
    assert!(denied.is_err(), "clustered memory ledger must fail closed");

    clustered.allow_process_local(ProcessLocalSurface::Ledger);
    let placement = Arc::new(SwitchablePlacement::new(10));
    let store = Arc::new(MemoryLedgerStore::new());
    let mut harness = PluginHarness::new()
        .topology(clustered)
        .state(InstalledLedgerPlacement::new(placement.clone()))
        .plugin(LedgerPlugin::new().with_store(store.clone()))
        .boot()
        .await
        .expect("boot with acknowledged topology");

    let service = harness.app().ledger().expect("service");
    let group = "shard-1";
    service
        .create_accounts(group, vec![make_account(1, 1, 10, AccountFlags::NONE)])
        .await
        .expect("create account under fence 10");

    store.claim_group(group, 20).await.expect("external claim");
    let stale_err = service
        .create_accounts(group, vec![make_account(2, 1, 10, AccountFlags::NONE)])
        .await
        .expect_err("stale fence must fail and evict shard");
    assert!(matches!(stale_err, LedgerError::FenceStale { .. }));

    placement.set_foreign();
    let foreign_err = service
        .create_accounts(group, vec![make_account(2, 1, 10, AccountFlags::NONE)])
        .await
        .expect_err("foreign must reject");
    assert!(matches!(foreign_err, LedgerError::ForeignGroup { .. }));

    placement.set_fence(30);
    let ok = service
        .create_accounts(group, vec![make_account(2, 1, 10, AccountFlags::NONE)])
        .await
        .expect("rebuild under fence 30");
    assert_eq!(ok, vec![CreateAccountResult::Ok]);
    assert!(service.account(group, 1).await.expect("acc 1").is_some());
    assert!(service.account(group, 2).await.expect("acc 2").is_some());

    harness.shutdown().await.expect("shutdown");
}
