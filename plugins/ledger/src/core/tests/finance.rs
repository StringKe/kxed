//! 金融场景测试：分账、预授权超时与部分/多次退款防超退。

use super::super::{
    Account, AccountFlags, CreateTransferResult, LedgerEngine, Transfer, TransferFlags,
};
use super::{
    assert_balanced, fund_account, must_create_accounts, user_account, CODE_FEE, CODE_MERCHANT,
    CODE_TREASURY, LEDGER_USD, TX_AUTH, TX_CAPTURE, TX_FEE, TX_PAY, TX_REFUND, TX_VOID,
};

#[test]
fn linked_split_payment_and_atomic_rollback() {
    let mut engine = LedgerEngine::new();
    must_create_accounts(
        &mut engine,
        &[
            Account::new(1, LEDGER_USD, CODE_TREASURY, AccountFlags::NONE),
            user_account(10, LEDGER_USD),
            Account::new(20, LEDGER_USD, CODE_MERCHANT, AccountFlags::NONE),
            Account::new(30, LEDGER_USD, CODE_FEE, AccountFlags::NONE),
        ],
        1_000,
    );
    fund_account(&mut engine, 100, 1, 10, 1_000, LEDGER_USD, 1_001);

    let chain = [
        Transfer::new(101, 10, 20, 950, LEDGER_USD, TX_PAY, TransferFlags::LINKED),
        Transfer::new(102, 10, 30, 50, LEDGER_USD, TX_FEE, TransferFlags::NONE),
    ];
    let (res, batch) = engine.create_transfers(&chain, 1_002);
    assert_eq!(
        res,
        vec![
            CreateTransferResult::Ok {
                effective_amount: 950
            },
            CreateTransferResult::Ok {
                effective_amount: 50
            },
        ]
    );
    assert_eq!(batch.transfers.len(), 2);
    assert_eq!(engine.account(10).unwrap().available_credit_balance(), 0);
    assert_eq!(engine.account(20).unwrap().credits_posted, 950);
    assert_eq!(engine.account(30).unwrap().credits_posted, 50);

    // 余额不足触发第二笔失败，整链原子回滚。
    fund_account(&mut engine, 103, 1, 10, 500, LEDGER_USD, 1_003);
    let failing = [
        Transfer::new(104, 10, 20, 480, LEDGER_USD, TX_PAY, TransferFlags::LINKED),
        Transfer::new(105, 10, 30, 50, LEDGER_USD, TX_FEE, TransferFlags::NONE),
    ];
    let (res, batch) = engine.create_transfers(&failing, 1_004);
    assert_eq!(
        res,
        vec![
            CreateTransferResult::LinkedEventFailed,
            CreateTransferResult::ExceedsCredits,
        ]
    );
    assert!(batch.is_empty());
    assert_eq!(engine.account(10).unwrap().available_credit_balance(), 500);
    assert_balanced(&engine, LEDGER_USD);
}

#[test]
fn pending_partial_capture_and_deterministic_timeout() {
    let mut engine = LedgerEngine::new();
    must_create_accounts(
        &mut engine,
        &[
            Account::new(1, LEDGER_USD, CODE_TREASURY, AccountFlags::NONE),
            user_account(10, LEDGER_USD),
            Account::new(20, LEDGER_USD, CODE_MERCHANT, AccountFlags::NONE),
        ],
        1_000,
    );
    fund_account(&mut engine, 100, 1, 10, 1_000, LEDGER_USD, 1_001);

    let mut auth1 = Transfer::new(
        201,
        10,
        20,
        400,
        LEDGER_USD,
        TX_AUTH,
        TransferFlags::PENDING,
    );
    auth1.timeout_ms = 5_000;
    let (res, _) = engine.create_transfers(&[auth1], 2_000);
    assert_eq!(
        res,
        vec![CreateTransferResult::Ok {
            effective_amount: 400
        }]
    );
    assert_eq!(engine.account(10).unwrap().available_credit_balance(), 600);

    // 部分核销 260，自动释放多余 140 冻结额。
    let mut cap1 = Transfer::new(
        202,
        10,
        20,
        260,
        LEDGER_USD,
        TX_CAPTURE,
        TransferFlags::POST_PENDING,
    );
    cap1.pending_id = 201;
    let (res, batch) = engine.create_transfers(&[cap1], 4_000);
    assert_eq!(
        res,
        vec![CreateTransferResult::Ok {
            effective_amount: 260
        }]
    );
    assert_eq!(batch.resolved_pendings.len(), 1);
    assert_eq!(engine.account(10).unwrap().debits_pending, 0);
    assert_eq!(engine.account(10).unwrap().available_credit_balance(), 740);
    assert_eq!(engine.account(20).unwrap().credits_posted, 260);

    // 第二笔预授权超时后禁止核销，但允许 VOID_PENDING 释放挂账。
    let mut auth2 = Transfer::new(
        203,
        10,
        20,
        300,
        LEDGER_USD,
        TX_AUTH,
        TransferFlags::PENDING,
    );
    auth2.timeout_ms = 1_000;
    engine.create_transfers(&[auth2], 5_000);

    let mut expired_cap = Transfer::new(
        204,
        0,
        0,
        300,
        LEDGER_USD,
        TX_CAPTURE,
        TransferFlags::POST_PENDING,
    );
    expired_cap.pending_id = 203;
    let (res, _) = engine.create_transfers(&[expired_cap], 6_000);
    assert_eq!(res, vec![CreateTransferResult::PendingTransferExpired]);

    let mut void_expired = Transfer::new(
        205,
        0,
        0,
        0,
        LEDGER_USD,
        TX_VOID,
        TransferFlags::VOID_PENDING,
    );
    void_expired.pending_id = 203;
    let (res, _) = engine.create_transfers(&[void_expired], 6_001);
    assert_eq!(
        res,
        vec![CreateTransferResult::Ok {
            effective_amount: 300
        }]
    );
    assert_eq!(engine.account(10).unwrap().debits_pending, 0);
    assert_eq!(engine.account(10).unwrap().available_credit_balance(), 740);
    assert_balanced(&engine, LEDGER_USD);
}

#[test]
fn partial_refunds_prevent_over_refund_and_block_full_void() {
    let mut engine = LedgerEngine::new();
    must_create_accounts(
        &mut engine,
        &[
            Account::new(1, LEDGER_USD, CODE_TREASURY, AccountFlags::NONE),
            user_account(10, LEDGER_USD),
            Account::new(20, LEDGER_USD, CODE_MERCHANT, AccountFlags::NONE),
        ],
        1_000,
    );
    fund_account(&mut engine, 100, 1, 10, 1_000, LEDGER_USD, 1_001);
    engine.create_transfers(
        &[Transfer::new(
            300,
            10,
            20,
            500,
            LEDGER_USD,
            TX_PAY,
            TransferFlags::NONE,
        )],
        1_002,
    );

    let mut r1 = Transfer::new(
        301,
        20,
        10,
        200,
        LEDGER_USD,
        TX_REFUND,
        TransferFlags::REFUND,
    );
    r1.pending_id = 300;
    let mut r2 = Transfer::new(
        302,
        20,
        10,
        250,
        LEDGER_USD,
        TX_REFUND,
        TransferFlags::REFUND,
    );
    r2.pending_id = 300;
    let mut r3_over = Transfer::new(
        303,
        20,
        10,
        51,
        LEDGER_USD,
        TX_REFUND,
        TransferFlags::REFUND,
    );
    r3_over.pending_id = 300;
    let mut r4_exact = Transfer::new(
        304,
        20,
        10,
        50,
        LEDGER_USD,
        TX_REFUND,
        TransferFlags::REFUND,
    );
    r4_exact.pending_id = 300;

    let (res, batch) = engine.create_transfers(&[r1, r2, r3_over, r4_exact], 2_000);
    assert_eq!(
        res,
        vec![
            CreateTransferResult::Ok {
                effective_amount: 200
            },
            CreateTransferResult::Ok {
                effective_amount: 250
            },
            CreateTransferResult::ExceedsRefundableAmount,
            CreateTransferResult::Ok {
                effective_amount: 50
            },
        ]
    );
    assert_eq!(engine.refunded_amount(300), 500);
    assert!(!batch.refund_deltas.is_empty());

    // 已有退款的原单禁止整单冲正。
    let mut void_after_refund = Transfer::new(
        305,
        0,
        0,
        0,
        LEDGER_USD,
        TX_VOID,
        TransferFlags::VOID_OR_TOMBSTONE,
    );
    void_after_refund.pending_id = 300;
    let (res, _) = engine.create_transfers(&[void_after_refund], 2_001);
    assert_eq!(res, vec![CreateTransferResult::VoidTargetHasRefunds]);
    assert_balanced(&engine, LEDGER_USD);
}
