//! 审查回归测试：幂等零账户重放、冷热一致性、在途禁关户、冲正绑定校验、局内溢出与批次去重。

use super::super::{
    Account, AccountFlags, CreateTransferResult, LedgerConfig, LedgerEngine, SessionError,
    SessionLedger, Transfer, TransferFlags,
};
use super::{
    assert_balanced, fund_account, must_create_accounts, user_account, CODE_MERCHANT,
    CODE_TREASURY, LEDGER_USD, TX_AUTH, TX_CAPTURE, TX_PAY, TX_REFUND, TX_VOID,
};

#[test]
fn zero_account_pending_and_void_replays_stay_idempotent() {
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
    fund_account(&mut engine, 1, 1, 10, 1_000, LEDGER_USD, 1_001);

    // POST_PENDING 传入 0 账户，落盘为真实账户、原样重放返回 Exists、错账户重放报错、后续可退款与冲正。
    let p1 = Transfer::new(10, 10, 20, 200, LEDGER_USD, TX_AUTH, TransferFlags::PENDING);
    engine.create_transfers(&[p1], 1_002);
    let mut cap = Transfer::new(
        11,
        0,
        0,
        150,
        LEDGER_USD,
        TX_CAPTURE,
        TransferFlags::POST_PENDING,
    );
    cap.pending_id = 10;
    let (res, batch) = engine.create_transfers(&[cap], 1_003);
    assert_eq!(
        res,
        vec![CreateTransferResult::Ok {
            effective_amount: 150
        }]
    );
    assert_eq!(batch.transfers[0].transfer.debit_account_id, 10);
    assert_eq!(batch.transfers[0].transfer.credit_account_id, 20);
    assert_eq!(
        engine.create_transfers(&[cap], 1_004).0,
        vec![CreateTransferResult::Exists]
    );
    let mut bad_cap = cap;
    bad_cap.credit_account_id = 999;
    assert_eq!(
        engine.create_transfers(&[bad_cap], 1_004).0,
        vec![CreateTransferResult::ExistsWithDifferentPayload]
    );
    let mut refund_cap =
        Transfer::new(16, 20, 10, 50, LEDGER_USD, TX_REFUND, TransferFlags::REFUND);
    refund_cap.pending_id = 11;
    assert_eq!(
        engine.create_transfers(&[refund_cap], 1_004).0,
        vec![CreateTransferResult::Ok {
            effective_amount: 50
        }]
    );
    // 另一笔零账户 POST_PENDING 后直接 VOID_OR_TOMBSTONE 冲正成功。
    let p1b = Transfer::new(17, 10, 20, 100, LEDGER_USD, TX_AUTH, TransferFlags::PENDING);
    engine.create_transfers(&[p1b], 1_004);
    let mut cap_b = Transfer::new(
        18,
        0,
        0,
        100,
        LEDGER_USD,
        TX_CAPTURE,
        TransferFlags::POST_PENDING,
    );
    cap_b.pending_id = 17;
    engine.create_transfers(&[cap_b], 1_004);
    let mut void_cap_b = Transfer::new(
        19,
        0,
        0,
        0,
        LEDGER_USD,
        TX_VOID,
        TransferFlags::VOID_OR_TOMBSTONE,
    );
    void_cap_b.pending_id = 18;
    assert_eq!(
        engine.create_transfers(&[void_cap_b], 1_004).0,
        vec![CreateTransferResult::Ok {
            effective_amount: 100
        }]
    );

    // VOID_PENDING 传入 0 账户，重放必须返回 Exists。
    let p2 = Transfer::new(12, 10, 20, 100, LEDGER_USD, TX_AUTH, TransferFlags::PENDING);
    engine.create_transfers(&[p2], 1_005);
    let mut void_p = Transfer::new(
        13,
        0,
        0,
        0,
        LEDGER_USD,
        TX_VOID,
        TransferFlags::VOID_PENDING,
    );
    void_p.pending_id = 12;
    assert_eq!(
        engine.create_transfers(&[void_p], 1_006).0,
        vec![CreateTransferResult::Ok {
            effective_amount: 100
        }]
    );
    assert_eq!(
        engine.create_transfers(&[void_p], 1_007).0,
        vec![CreateTransferResult::Exists]
    );

    // VOID_OR_TOMBSTONE 冲正已入账单传入 0 账户，重放必须返回 Exists。
    let pay = Transfer::new(14, 10, 20, 80, LEDGER_USD, TX_PAY, TransferFlags::NONE);
    engine.create_transfers(&[pay], 1_008);
    let mut rev = Transfer::new(
        15,
        0,
        0,
        0,
        LEDGER_USD,
        TX_VOID,
        TransferFlags::VOID_OR_TOMBSTONE,
    );
    rev.pending_id = 14;
    assert_eq!(
        engine.create_transfers(&[rev], 1_009).0,
        vec![CreateTransferResult::Ok {
            effective_amount: 80
        }]
    );
    assert_eq!(
        engine.create_transfers(&[rev], 1_010).0,
        vec![CreateTransferResult::Exists]
    );
    assert_balanced(&engine, LEDGER_USD);
}

#[test]
fn cold_absent_cleared_on_commit_and_eviction_cleans_refunds() {
    let mut engine = LedgerEngine::with_config(LedgerConfig {
        max_linked_chain: 64,
        cold_store_backed: true,
    });
    must_create_accounts(
        &mut engine,
        &[
            Account::new(1, LEDGER_USD, CODE_TREASURY, AccountFlags::NONE),
            user_account(10, LEDGER_USD),
            Account::new(20, LEDGER_USD, CODE_MERCHANT, AccountFlags::NONE),
        ],
        1_000,
    );
    fund_account(&mut engine, 1, 1, 10, 1_000, LEDGER_USD, 1_001);

    // 先标记 900 不存在，随后 900 实际入账并被淘汰，再次 VOID_OR_TOMBSTONE 必须触发 NeedColdLoad。
    engine.mark_cold_transfer_absent(900);
    let pay = Transfer::new(900, 10, 20, 100, LEDGER_USD, TX_PAY, TransferFlags::NONE);
    assert_eq!(
        engine.create_transfers(&[pay], 1_002).0,
        vec![CreateTransferResult::Ok {
            effective_amount: 100
        }]
    );
    let mut r1 = Transfer::new(
        901,
        20,
        10,
        40,
        LEDGER_USD,
        TX_REFUND,
        TransferFlags::REFUND,
    );
    r1.pending_id = 900;
    engine.create_transfers(&[r1], 1_003);
    assert_eq!(engine.refunded_amount(900), 40);

    let evicted = engine.evict_transfer_from_hot_window(900).unwrap();
    assert_eq!(engine.refunded_amount(900), 0);

    let mut void_900 = Transfer::new(
        902,
        0,
        0,
        0,
        LEDGER_USD,
        TX_VOID,
        TransferFlags::VOID_OR_TOMBSTONE,
    );
    void_900.pending_id = 900;
    assert_eq!(
        engine.create_transfers(&[void_900], 1_004).0,
        vec![CreateTransferResult::NeedColdLoad(900)]
    );

    // 注入冷单且 refunded_total = 0 会清零残留退款记录。
    engine.inject_cold_transfer(evicted, 0);
    assert_eq!(engine.refunded_amount(900), 0);
    assert_balanced(&engine, LEDGER_USD);
}

#[test]
fn closing_blocked_when_pending_exists_and_void_open_pending_validates_binding() {
    let mut engine = LedgerEngine::new();
    must_create_accounts(
        &mut engine,
        &[
            Account::new(1, LEDGER_USD, CODE_TREASURY, AccountFlags::NONE),
            user_account(10, LEDGER_USD),
            Account::new(20, LEDGER_USD, CODE_MERCHANT, AccountFlags::NONE),
            Account::new(21, LEDGER_USD, CODE_MERCHANT, AccountFlags::NONE),
        ],
        1_000,
    );
    fund_account(&mut engine, 1, 1, 10, 1_000, LEDGER_USD, 1_001);

    // 禁止 PENDING 与 CLOSING_* 同时出现。
    let bad_pending = Transfer::new(
        10,
        10,
        20,
        100,
        LEDGER_USD,
        TX_AUTH,
        TransferFlags::PENDING | TransferFlags::CLOSING_DEBIT,
    );
    assert_eq!(
        engine.create_transfers(&[bad_pending], 1_002).0,
        vec![CreateTransferResult::MutuallyExclusiveFlags]
    );

    // 存在在途预留时，普通转账带 CLOSING_DEBIT 必须拒绝。
    let hold = Transfer::new(11, 10, 20, 200, LEDGER_USD, TX_AUTH, TransferFlags::PENDING);
    engine.create_transfers(&[hold], 1_003);
    let close_while_pending = Transfer::new(
        12,
        10,
        20,
        10,
        LEDGER_USD,
        TX_PAY,
        TransferFlags::CLOSING_DEBIT,
    );
    assert_eq!(
        engine.create_transfers(&[close_while_pending], 1_004).0,
        vec![CreateTransferResult::AccountHasPendingTransfers]
    );

    // VOID_OR_TOMBSTONE 冲正 Open 预留单传入错误账户或金额必须返回 PendingTransferMismatch。
    let mut bad_void = Transfer::new(
        13,
        10,
        21,
        200,
        LEDGER_USD,
        TX_VOID,
        TransferFlags::VOID_OR_TOMBSTONE,
    );
    bad_void.pending_id = 11;
    assert_eq!(
        engine.create_transfers(&[bad_void], 1_005).0,
        vec![CreateTransferResult::PendingTransferMismatch]
    );

    // 释放最后一笔在途预留的同时关闭账户允许成功。
    let mut void_and_close = Transfer::new(
        14,
        10,
        20,
        200,
        LEDGER_USD,
        TX_VOID,
        TransferFlags::VOID_OR_TOMBSTONE | TransferFlags::CLOSING_DEBIT,
    );
    void_and_close.pending_id = 11;
    assert_eq!(
        engine.create_transfers(&[void_and_close], 1_006).0,
        vec![CreateTransferResult::Ok {
            effective_amount: 200
        }]
    );
    assert!(engine.account(10).unwrap().is_closed());
    assert_balanced(&engine, LEDGER_USD);
}

#[test]
fn session_total_buy_in_overflow_and_batch_refund_deltas_dedup() {
    let mut session = SessionLedger::new(1, LEDGER_USD);
    let half_plus = u128::MAX / 2 + 10;
    assert!(session.buy_in(10, half_plus).is_ok());
    assert_eq!(session.buy_in(11, half_plus), Err(SessionError::Overflow));
    assert!(session.is_conserved());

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
    fund_account(&mut engine, 1, 1, 10, 500, LEDGER_USD, 1_001);
    engine.create_transfers(
        &[Transfer::new(
            50,
            10,
            20,
            300,
            LEDGER_USD,
            TX_PAY,
            TransferFlags::NONE,
        )],
        1_002,
    );
    let mut r1 = Transfer::new(
        51,
        20,
        10,
        100,
        LEDGER_USD,
        TX_REFUND,
        TransferFlags::REFUND,
    );
    r1.pending_id = 50;
    let mut r2 = Transfer::new(52, 20, 10, 80, LEDGER_USD, TX_REFUND, TransferFlags::REFUND);
    r2.pending_id = 50;
    let (_, batch) = engine.create_transfers(&[r1, r2], 1_003);
    assert_eq!(batch.refund_deltas.len(), 1);
    assert_eq!(batch.refund_deltas[0].original_transfer_id, 50);
    assert_eq!(batch.refund_deltas[0].refunded_total, 180);
    assert_balanced(&engine, LEDGER_USD);
}
