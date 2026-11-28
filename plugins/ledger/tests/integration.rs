use std::sync::atomic::{AtomicU64, Ordering};
use std::sync::Arc;

use kxed_core::testing::PluginHarness;
use kxed_core::{ProcessLocalSurface, ProcessTopology};
use kxed_plugin_ledger::{
    Account, AccountFlags, AppCtxLedger, CreateAccountResult, CreateTransferResult,
    InstalledLedgerPlacement, LedgerBackendKind, LedgerConfig, LedgerError, LedgerOwnership,
    LedgerPlacement, LedgerPlugin, LedgerService, MemoryLedgerStore, Transfer, TransferFlags,
};
use tempfile::TempDir;

const LEDGER_USD: u32 = 1;
const LEDGER_GOLD: u32 = 2;

fn make_account(id: u128, ledger: u32, code: u16, flags: AccountFlags) -> Account {
    Account::new(id, ledger, code, flags)
}

#[tokio::test]
async fn plugin_lifecycle_wal_recovery_and_business_scenarios() {
    let wal_dir = TempDir::new().expect("tempdir");
    let wal_path = wal_dir.path().to_string_lossy().into_owned();
    let mut cfg = LedgerConfig::default();
    cfg.backend = LedgerBackendKind::Wal;
    cfg.wal_dir = wal_path;
    cfg.batch_size = 16;
    cfg.batch_wait = std::time::Duration::from_millis(5);
    cfg.hot_window_limit = 1_000;
    cfg.max_linked_chain = 64;

    let mut harness = PluginHarness::new()
        .config(cfg.clone())
        .plugin(LedgerPlugin::new())
        .boot()
        .await
        .expect("boot wal ledger plugin");

    let service: Arc<LedgerService> = harness
        .app()
        .ledger()
        .expect("AppCtxLedger should resolve LedgerService");
    let group = "tenant-alpha";

    // 创建资金池、用户、商户、平台抽佣、外汇对手与游戏托管账户。
    let accounts = vec![
        make_account(1, LEDGER_USD, 100, AccountFlags::NONE),
        make_account(2, LEDGER_USD, 101, AccountFlags::DEBITS_MUST_NOT_EXCEED_CREDITS),
        make_account(3, LEDGER_USD, 102, AccountFlags::NONE),
        make_account(4, LEDGER_USD, 103, AccountFlags::NONE),
        make_account(5, LEDGER_GOLD, 200, AccountFlags::NONE),
        make_account(6, LEDGER_GOLD, 201, AccountFlags::DEBITS_MUST_NOT_EXCEED_CREDITS),
        make_account(7, LEDGER_GOLD, 202, AccountFlags::DEBITS_MUST_NOT_EXCEED_CREDITS),
        make_account(8, LEDGER_GOLD, 203, AccountFlags::DEBITS_MUST_NOT_EXCEED_CREDITS),
    ];
    let created = service
        .create_accounts(group, accounts)
        .await
        .expect("create accounts");
    assert!(created.iter().all(|r| *r == CreateAccountResult::Ok));

    // 给用户 2 充值 100_000 USD，给金币池 5 给玩家 6/7 各发 1_000 GOLD。
    let seed = service
        .create_transfers(
            group,
            vec![
                Transfer::new(100, 1, 2, 100_000, LEDGER_USD, 1, TransferFlags::NONE),
                Transfer::new(101, 5, 6, 1_000, LEDGER_GOLD, 1, TransferFlags::NONE),
                Transfer::new(102, 5, 7, 1_000, LEDGER_GOLD, 1, TransferFlags::NONE),
            ],
        )
        .await
        .expect("seed balances");
    assert!(seed.iter().all(|r| r.is_committed()));

    // 1. 并发批提交 + 金融分账 LINKED 原子链（16 笔并发，每笔 100 = 商户 80 + 平台 20）。
    let mut tasks = Vec::new();
    for i in 0..16u128 {
        let svc = Arc::clone(&service);
        tasks.push(tokio::spawn(async move {
            let base = 1_000 + i * 10;
            svc.create_transfers(
                group,
                vec![
                    Transfer::new(base, 2, 3, 80, LEDGER_USD, 10, TransferFlags::LINKED),
                    Transfer::new(base + 1, 2, 4, 20, LEDGER_USD, 11, TransferFlags::NONE),
                ],
            )
            .await
            .expect("concurrent split")
        }));
    }
    for task in tasks {
        let res = task.await.expect("join");
        assert_eq!(
            res,
            vec![
                CreateTransferResult::Ok { effective_amount: 80 },
                CreateTransferResult::Ok { effective_amount: 20 },
            ]
        );
    }

    // 2. 跨币种闪兑：用户 2 付 500 USD 给池 1，池 5 付 5_000 GOLD 给玩家 6（原子链）。
    let swap = service
        .create_transfers(
            group,
            vec![
                Transfer::new(2_000, 2, 1, 500, LEDGER_USD, 20, TransferFlags::LINKED),
                Transfer::new(2_001, 5, 6, 5_000, LEDGER_GOLD, 21, TransferFlags::NONE),
            ],
        )
        .await
        .expect("cross-ledger swap");
    assert!(swap.iter().all(|r| r.is_committed()));

    // 3. 冷单退款：手动淘汰原单 1_000，再发起部分退款 30 与超额退款 60。
    assert!(service.evict_hot_transfer(group, 1_000).await.expect("evict"));
    let mut refund_ok = Transfer::new(3_000, 3, 2, 30, LEDGER_USD, 30, TransferFlags::REFUND);
    refund_ok.pending_id = 1_000;
    let mut refund_over = Transfer::new(3_001, 3, 2, 60, LEDGER_USD, 30, TransferFlags::REFUND);
    refund_over.pending_id = 1_000;
    let refund_res = service
        .create_transfers(group, vec![refund_ok, refund_over])
        .await
        .expect("cold refund");
    assert_eq!(
        refund_res,
        vec![
            CreateTransferResult::Ok { effective_amount: 30 },
            CreateTransferResult::ExceedsRefundableAmount,
        ]
    );

    // 4. 游戏空回滚：对未到达的扣款单 4_000 发起 VOID_OR_TOMBSTONE，随后迟到扣款被墓碑拦截。
    let mut void_noop = Transfer::new(4_001, 0, 0, 1, LEDGER_GOLD, 40, TransferFlags::VOID_OR_TOMBSTONE);
    void_noop.pending_id = 4_000;
    let late_debit = Transfer::new(4_000, 6, 5, 100, LEDGER_GOLD, 40, TransferFlags::NONE);
    let void_res = service
        .create_transfers(group, vec![void_noop, late_debit])
        .await
        .expect("void tombstone");
    assert_eq!(
        void_res,
        vec![
            CreateTransferResult::VoidedNoop,
            CreateTransferResult::BlockedByTombstone,
        ]
    );

    // 5. 局内子账本 SessionLedger 净额结算回写。
    let buy_in = service
        .create_transfers(
            group,
            vec![
                Transfer::new(5_000, 6, 8, 200, LEDGER_GOLD, 50, TransferFlags::LINKED),
                Transfer::new(5_001, 7, 8, 200, LEDGER_GOLD, 50, TransferFlags::NONE),
            ],
        )
        .await
        .expect("session buy-in");
    assert!(buy_in.iter().all(|r| r.is_committed()));

    let mut session = service.new_session(99, LEDGER_GOLD);
    session.buy_in(6, 200).expect("seat 6");
    session.buy_in(7, 200).expect("seat 7");
    session.transfer(6, 7, 50).expect("in-session transfer");
    assert!(session.is_conserved());
    let _entries = session.settle().expect("settle");
    let payouts = session
        .build_payout_transfers(8, 5_100, 51)
        .expect("payout transfers");
    let payout_res = service
        .create_transfers(group, payouts)
        .await
        .expect("commit payout");
    assert!(payout_res.iter().all(|r| r.is_committed()));

    // 保存检查点快照后再追加一笔尾日志，测试快照 + 尾日志混合恢复。
    let snap = service.save_snapshot(group).await.expect("save snapshot");
    assert!(snap.commit_seq > 0);
    let tail = service
        .create_transfers(
            group,
            vec![Transfer::new(6_000, 2, 3, 50, LEDGER_USD, 10, TransferFlags::NONE)],
        )
        .await
        .expect("tail transfer");
    assert_eq!(tail, vec![CreateTransferResult::Ok { effective_amount: 50 }]);

    let usd_before = service.trial_balance(group, LEDGER_USD).await.expect("tb usd");
    let gold_before = service.trial_balance(group, LEDGER_GOLD).await.expect("tb gold");
    assert!(usd_before.balanced && gold_before.balanced);
    let user2_before = service.account(group, 2).await.expect("acc 2").expect("exists");
    let seat7_before = service.account(group, 7).await.expect("acc 7").expect("exists");

    // 优雅 drain + shutdown，再重启新实例验证零丢账。
    harness.shutdown().await.expect("shutdown wal plugin");

    let mut restarted = PluginHarness::new()
        .config(cfg)
        .plugin(LedgerPlugin::new())
        .boot()
        .await
        .expect("reboot wal plugin");
    let recovered = restarted.app().ledger().expect("recovered service");

    let user2_after = recovered.account(group, 2).await.expect("acc 2").expect("exists");
    let seat7_after = recovered.account(group, 7).await.expect("acc 7").expect("exists");
    assert_eq!(user2_after.credits_posted, user2_before.credits_posted);
    assert_eq!(user2_after.debits_posted, user2_before.debits_posted);
    assert_eq!(seat7_after.credits_posted, seat7_before.credits_posted);
    assert_eq!(seat7_after.debits_posted, seat7_before.debits_posted);
    assert_eq!(
        recovered.trial_balance(group, LEDGER_USD).await.expect("tb"),
        usd_before
    );
    assert_eq!(
        recovered.trial_balance(group, LEDGER_GOLD).await.expect("tb"),
        gold_before
    );

    // 重启后继续校验原单 1_000 的已退金额未丢失（已退 30，剩余 50，再退 51 应被拒）。
    let mut refund_again = Transfer::new(6_001, 3, 2, 51, LEDGER_USD, 30, TransferFlags::REFUND);
    refund_again.pending_id = 1_000;
    let res = recovered
        .create_transfers(group, vec![refund_again])
        .await
        .expect("post-restart refund check");
    assert_eq!(res, vec![CreateTransferResult::ExceedsRefundableAmount]);
    restarted.shutdown().await.expect("shutdown restarted");
}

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
    // 集群模式未放行 ledger 时，memory 后端必须 fail-closed 拒绝启动。
    let clustered = ProcessTopology::default();
    clustered.mark_clustered();
    let denied = PluginHarness::new()
        .topology(clustered.clone())
        .plugin(LedgerPlugin::new())
        .boot()
        .await;
    assert!(denied.is_err(), "clustered memory ledger must fail closed");

    // 显式放行 ProcessLocalSurface::Ledger 后可正常启动，且优先使用宿主注入的 InstalledLedgerPlacement。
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

    // 模拟外部抢占更高 fence=20，使当前分片落盘触发 FenceStale 并被驱逐。
    use kxed_plugin_ledger::LedgerStore;
    store.claim_group(group, 20).await.expect("external claim");
    let stale_err = service
        .create_accounts(group, vec![make_account(2, 1, 10, AccountFlags::NONE)])
        .await
        .expect_err("stale fence must fail and evict shard");
    assert!(matches!(stale_err, LedgerError::FenceStale { .. }));

    // 归属切换为 Foreign 时拒绝写入。
    placement.set_foreign();
    let foreign_err = service
        .create_accounts(group, vec![make_account(2, 1, 10, AccountFlags::NONE)])
        .await
        .expect_err("foreign must reject");
    assert!(matches!(foreign_err, LedgerError::ForeignGroup { .. }));

    // 重新拿到更高 fence=30 后自动从存储重建并恢复服务。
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
