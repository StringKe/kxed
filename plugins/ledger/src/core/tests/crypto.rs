//! 虚拟币场景测试：18 位精度防溢出、跨币种 `LINKED` 原子闪兑、提现 Gas 退回。

use super::super::{
    Account, AccountFlags, CreateTransferResult, LedgerEngine, Transfer, TransferFlags,
};
use super::{
    assert_balanced, fund_account, must_create_accounts, user_account, CODE_FEE, CODE_TREASURY,
    LEDGER_ETH, LEDGER_USDT, TX_AUTH, TX_CAPTURE, TX_PAY, TX_SWAP,
};

const WEI_PER_ETH: u128 = 1_000_000_000_000_000_000;

#[test]
fn u128_18_decimals_precision_and_overflow_guard() {
    let mut engine = LedgerEngine::new();
    must_create_accounts(
        &mut engine,
        &[
            Account::new(1, LEDGER_ETH, CODE_TREASURY, AccountFlags::NONE),
            user_account(10, LEDGER_ETH),
            user_account(11, LEDGER_ETH),
        ],
        1_000,
    );
    let huge = 100_000_000u128 * WEI_PER_ETH + 123_456_789_012_345_678u128;
    fund_account(&mut engine, 1, 1, 10, huge, LEDGER_ETH, 1_001);
    assert_eq!(engine.account(10).unwrap().available_credit_balance(), huge);

    // 接近 u128::MAX 的转账必须被 checked_add 拦截为 Overflow。
    let overflow_tx = Transfer::new(
        2,
        1,
        10,
        u128::MAX,
        LEDGER_ETH,
        TX_PAY,
        TransferFlags::NONE,
    );
    assert_eq!(
        engine.create_transfers(&[overflow_tx], 1_002).0,
        vec![CreateTransferResult::Overflow]
    );
    assert_balanced(&engine, LEDGER_ETH);
}

#[test]
fn cross_ledger_linked_atomic_swap_and_rollback() {
    let mut engine = LedgerEngine::new();
    must_create_accounts(
        &mut engine,
        &[
            Account::new(1, LEDGER_USDT, CODE_TREASURY, AccountFlags::NONE),
            Account::new(2, LEDGER_ETH, CODE_TREASURY, AccountFlags::NONE),
            user_account(10, LEDGER_USDT),
            user_account(11, LEDGER_ETH),
            user_account(20, LEDGER_USDT),
            user_account(21, LEDGER_ETH),
        ],
        1_000,
    );
    // 用户 A 有 3500 USDT，做市商 B 有 2 ETH。
    fund_account(&mut engine, 10, 1, 10, 3_500 * WEI_PER_ETH, LEDGER_USDT, 1_001);
    fund_account(&mut engine, 11, 2, 21, 2 * WEI_PER_ETH, LEDGER_ETH, 1_001);

    // 跨币种原子闪兑：A 付 3000 USDT 给 B，同时 B 付 1 ETH 给 A。
    let swap = [
        Transfer::new(
            100,
            10,
            20,
            3_000 * WEI_PER_ETH,
            LEDGER_USDT,
            TX_SWAP,
            TransferFlags::LINKED,
        ),
        Transfer::new(
            101,
            21,
            11,
            WEI_PER_ETH,
            LEDGER_ETH,
            TX_SWAP,
            TransferFlags::NONE,
        ),
    ];
    let (res, _) = engine.create_transfers(&swap, 1_002);
    assert_eq!(
        res,
        vec![
            CreateTransferResult::Ok {
                effective_amount: 3_000 * WEI_PER_ETH
            },
            CreateTransferResult::Ok {
                effective_amount: WEI_PER_ETH
            },
        ]
    );
    assert_eq!(
        engine.account(10).unwrap().available_credit_balance(),
        500 * WEI_PER_ETH
    );
    assert_eq!(
        engine.account(11).unwrap().available_credit_balance(),
        WEI_PER_ETH
    );

    // 第二次闪兑做市商 ETH 不足（需要 2 ETH，仅剩 1 ETH），整条跨币种链回滚。
    let failed_swap = [
        Transfer::new(
            102,
            10,
            20,
            500 * WEI_PER_ETH,
            LEDGER_USDT,
            TX_SWAP,
            TransferFlags::LINKED,
        ),
        Transfer::new(
            103,
            21,
            11,
            2 * WEI_PER_ETH,
            LEDGER_ETH,
            TX_SWAP,
            TransferFlags::NONE,
        ),
    ];
    let (res, batch) = engine.create_transfers(&failed_swap, 1_003);
    assert_eq!(
        res,
        vec![
            CreateTransferResult::LinkedEventFailed,
            CreateTransferResult::ExceedsCredits,
        ]
    );
    assert!(batch.is_empty());
    assert_balanced(&engine, LEDGER_USDT);
    assert_balanced(&engine, LEDGER_ETH);
}

#[test]
fn withdrawal_pending_with_unused_gas_refund() {
    let mut engine = LedgerEngine::new();
    must_create_accounts(
        &mut engine,
        &[
            Account::new(1, LEDGER_ETH, CODE_TREASURY, AccountFlags::NONE),
            user_account(10, LEDGER_ETH),
            Account::new(30, LEDGER_ETH, CODE_FEE, AccountFlags::NONE),
        ],
        1_000,
    );
    fund_account(&mut engine, 1, 1, 10, 5 * WEI_PER_ETH, LEDGER_ETH, 1_001);

    // 提现预留最大 Gas 0.05 ETH，链上实际仅消耗 0.012 ETH，多余 0.038 ETH 自动退回可用余额。
    let max_gas = 50_000_000_000_000_000u128;
    let actual_gas = 12_000_000_000_000_000u128;
    let hold = Transfer::new(
        200,
        10,
        30,
        max_gas,
        LEDGER_ETH,
        TX_AUTH,
        TransferFlags::PENDING,
    );
    engine.create_transfers(&[hold], 2_000);
    assert_eq!(
        engine.account(10).unwrap().available_credit_balance(),
        5 * WEI_PER_ETH - max_gas
    );

    let mut settle_gas = Transfer::new(
        201,
        10,
        30,
        actual_gas,
        LEDGER_ETH,
        TX_CAPTURE,
        TransferFlags::POST_PENDING,
    );
    settle_gas.pending_id = 200;
    let (res, _) = engine.create_transfers(&[settle_gas], 2_500);
    assert_eq!(
        res,
        vec![CreateTransferResult::Ok {
            effective_amount: actual_gas
        }]
    );
    assert_eq!(
        engine.account(10).unwrap().available_credit_balance(),
        5 * WEI_PER_ETH - actual_gas
    );
    assert_eq!(engine.account(30).unwrap().credits_posted, actual_gas);
    assert_balanced(&engine, LEDGER_ETH);
}
