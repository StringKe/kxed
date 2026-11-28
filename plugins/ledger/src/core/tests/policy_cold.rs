//! 花光追偿、关户、幂等冲突、策略风控与冷单回查协作测试。

use super::super::{
    Account, AccountFlags, CreateAccountResult, CreateTransferResult, LedgerConfig, LedgerEngine,
    LedgerPolicy, Transfer, TransferFlags,
};
use super::{
    assert_balanced, fund_account, must_create_accounts, user_account, CODE_DEBT, CODE_MERCHANT,
    CODE_TREASURY, LEDGER_USD, TX_PAY, TX_REFUND,
};

#[test]
fn balancing_debit_debt_recovery_and_account_closing() {
    let mut engine = LedgerEngine::new();
    must_create_accounts(
        &mut engine,
        &[
            Account::new(1, LEDGER_USD, CODE_TREASURY, AccountFlags::NONE),
            user_account(10, LEDGER_USD),
            Account::new(40, LEDGER_USD, CODE_DEBT, AccountFlags::NONE),
            Account::new(20, LEDGER_USD, CODE_MERCHANT, AccountFlags::NONE),
        ],
        1_000,
    );
    fund_account(&mut engine, 100, 1, 10, 120, LEDGER_USD, 1_001);

    // 应追偿 300：先花光主账户 120，剩余 180 记入欠款户并关闭欠款子户演示 CLOSING_DEBIT。
    let drain = Transfer::new(
        401,
        10,
        20,
        300,
        LEDGER_USD,
        TX_PAY,
        TransferFlags::BALANCING_DEBIT,
    );
    let (res, _) = engine.create_transfers(&[drain], 1_002);
    assert_eq!(
        res,
        vec![CreateTransferResult::Ok {
            effective_amount: 120
        }]
    );
    let remaining = 300 - 120;
    let debt_tx = Transfer::new(
        402,
        40,
        20,
        remaining,
        LEDGER_USD,
        TX_PAY,
        TransferFlags::CLOSING_DEBIT,
    );
    let (res, _) = engine.create_transfers(&[debt_tx], 1_003);
    assert_eq!(
        res,
        vec![CreateTransferResult::Ok {
            effective_amount: 180
        }]
    );
    assert!(engine.account(40).unwrap().is_closed());
    let after_close = Transfer::new(403, 40, 20, 1, LEDGER_USD, TX_PAY, TransferFlags::NONE);
    assert_eq!(
        engine.create_transfers(&[after_close], 1_004).0,
        vec![CreateTransferResult::AccountClosed]
    );
    assert_balanced(&engine, LEDGER_USD);
}

#[test]
fn idempotency_policy_restriction_and_cold_load_collaboration() {
    struct BlockTreasuryOutflow;
    impl LedgerPolicy for BlockTreasuryOutflow {
        fn validate_transfer(
            &self,
            transfer: &Transfer,
            debit: &Account,
            _credit: &Account,
        ) -> Result<(), u16> {
            if debit.code == CODE_TREASURY && transfer.code == TX_PAY {
                return Err(403);
            }
            Ok(())
        }
    }

    let mut engine = LedgerEngine::with_config(LedgerConfig {
        max_linked_chain: 64,
        cold_store_backed: true,
    })
    .with_policy(BlockTreasuryOutflow);

    let accs = [
        Account::new(1, LEDGER_USD, CODE_TREASURY, AccountFlags::NONE),
        user_account(10, LEDGER_USD),
        Account::new(20, LEDGER_USD, CODE_MERCHANT, AccountFlags::RESTRICTED),
    ];
    must_create_accounts(&mut engine, &accs, 1_000);
    // 账户幂等与载荷冲突。
    let mut conflict_acc = user_account(10, LEDGER_USD);
    conflict_acc.code = CODE_MERCHANT;
    let (res, _) = engine.create_accounts(&[accs[1], conflict_acc], 1_001);
    assert_eq!(
        res,
        vec![
            CreateAccountResult::Exists,
            CreateAccountResult::ExistsWithDifferentPayload,
        ]
    );

    // 策略拒绝误划系统金库。
    let illegal = Transfer::new(500, 1, 10, 100, LEDGER_USD, TX_PAY, TransferFlags::NONE);
    assert_eq!(
        engine.create_transfers(&[illegal], 1_002).0,
        vec![CreateTransferResult::PolicyDenied(403)]
    );

    // RESTRICTED 账户允许入金，禁止普通出金。
    fund_account(&mut engine, 501, 1, 10, 500, LEDGER_USD, 1_003);
    let pay = Transfer::new(502, 10, 20, 300, LEDGER_USD, TX_PAY, TransferFlags::NONE);
    assert_eq!(
        engine.create_transfers(&[pay], 1_004).0,
        vec![CreateTransferResult::Ok {
            effective_amount: 300
        }]
    );
    let restricted_out = Transfer::new(503, 20, 10, 50, LEDGER_USD, TX_PAY, TransferFlags::NONE);
    assert_eq!(
        engine.create_transfers(&[restricted_out], 1_005).0,
        vec![CreateTransferResult::AccountRestricted]
    );

    // 淘汰热窗口后，退款触发 NeedColdLoad(502)，冷加载注入后重试成功。
    let evicted = engine.evict_transfer_from_hot_window(502).unwrap();
    let mut refund = Transfer::new(
        504,
        20,
        10,
        100,
        LEDGER_USD,
        TX_REFUND,
        TransferFlags::REFUND,
    );
    refund.pending_id = 502;
    assert_eq!(
        engine.create_transfers(&[refund], 1_006).0,
        vec![CreateTransferResult::NeedColdLoad(502)]
    );
    engine.inject_cold_transfer(evicted, 0);
    assert_eq!(
        engine.create_transfers(&[refund], 1_007).0,
        vec![CreateTransferResult::Ok {
            effective_amount: 100
        }]
    );
    // 严格幂等与载荷冲突。
    let mut bad_replay = refund;
    bad_replay.amount = 101;
    assert_eq!(
        engine.create_transfers(&[refund, bad_replay], 1_008).0,
        vec![
            CreateTransferResult::Exists,
            CreateTransferResult::ExistsWithDifferentPayload,
        ]
    );
    assert_balanced(&engine, LEDGER_USD);
}
