//! 游戏场景测试：一步 `BET_WIN`+`Jackpot`、全额带入与级联扣款、空回滚墓碑、`SessionLedger` 多人结算。

use super::super::{
    Account, AccountFlags, CreateTransferResult, LedgerConfig, LedgerEngine, SessionError,
    SessionLedger, Transfer, TransferFlags,
};
use super::{
    assert_balanced, fund_account, must_create_accounts, user_account, CODE_BONUS, CODE_ESCROW,
    CODE_JACKPOT, CODE_TREASURY, LEDGER_GOLD, TX_BET, TX_SETTLE, TX_VOID, TX_WIN,
};

#[test]
fn single_step_bet_win_and_jackpot_atomic_chain() {
    let mut engine = LedgerEngine::new();
    must_create_accounts(
        &mut engine,
        &[
            Account::new(1, LEDGER_GOLD, CODE_TREASURY, AccountFlags::NONE),
            user_account(10, LEDGER_GOLD),
            Account::new(70, LEDGER_GOLD, CODE_JACKPOT, AccountFlags::NONE),
        ],
        1_000,
    );
    fund_account(&mut engine, 1, 1, 10, 1_000, LEDGER_GOLD, 1_001);

    // 一步原子完成：下注 100（其中 5 进入奖池）、中奖派彩 250。
    let spin = [
        Transfer::new(10, 10, 1, 95, LEDGER_GOLD, TX_BET, TransferFlags::LINKED),
        Transfer::new(11, 10, 70, 5, LEDGER_GOLD, TX_BET, TransferFlags::LINKED),
        Transfer::new(12, 1, 10, 250, LEDGER_GOLD, TX_WIN, TransferFlags::NONE),
    ];
    let (res, _) = engine.create_transfers(&spin, 1_002);
    assert_eq!(
        res,
        vec![
            CreateTransferResult::Ok {
                effective_amount: 95
            },
            CreateTransferResult::Ok {
                effective_amount: 5
            },
            CreateTransferResult::Ok {
                effective_amount: 250
            },
        ]
    );
    assert_eq!(
        engine.account(10).unwrap().available_credit_balance(),
        1_150
    );
    assert_eq!(engine.account(70).unwrap().credits_posted, 5);
    assert_balanced(&engine, LEDGER_GOLD);
}

#[test]
fn full_buy_in_and_bonus_plus_cash_cascade_debit() {
    let mut engine = LedgerEngine::new();
    must_create_accounts(
        &mut engine,
        &[
            Account::new(1, LEDGER_GOLD, CODE_TREASURY, AccountFlags::NONE),
            user_account(10, LEDGER_GOLD),
            Account::new(
                11,
                LEDGER_GOLD,
                CODE_BONUS,
                AccountFlags::DEBITS_MUST_NOT_EXCEED_CREDITS,
            ),
            Account::new(50, LEDGER_GOLD, CODE_ESCROW, AccountFlags::NONE),
        ],
        1_000,
    );
    fund_account(&mut engine, 1, 1, 10, 800, LEDGER_GOLD, 1_001);
    fund_account(&mut engine, 2, 1, 11, 30, LEDGER_GOLD, 1_001);

    // 真金 + 赠金级联扣款 100：先扣光赠金 30，再扣真金 70。
    let bonus_debit = Transfer::new(
        20,
        11,
        1,
        100,
        LEDGER_GOLD,
        TX_BET,
        TransferFlags::BALANCING_DEBIT,
    );
    let (res, _) = engine.create_transfers(&[bonus_debit], 1_002);
    let bonus_used = match res[0] {
        CreateTransferResult::Ok { effective_amount } => effective_amount,
        other => panic!("unexpected {other:?}"),
    };
    assert_eq!(bonus_used, 30);
    let cash_debit = Transfer::new(
        21,
        10,
        1,
        100 - bonus_used,
        LEDGER_GOLD,
        TX_BET,
        TransferFlags::NONE,
    );
    assert_eq!(
        engine.create_transfers(&[cash_debit], 1_002).0,
        vec![CreateTransferResult::Ok {
            effective_amount: 70
        }]
    );

    // 全额带入：传入 u128::MAX 自动截断为玩家剩余全部余额 730。
    let all_in = Transfer::new(
        22,
        10,
        50,
        u128::MAX,
        LEDGER_GOLD,
        TX_SETTLE,
        TransferFlags::BALANCING_DEBIT,
    );
    assert_eq!(
        engine.create_transfers(&[all_in], 1_003).0,
        vec![CreateTransferResult::Ok {
            effective_amount: 730
        }]
    );
    assert_eq!(engine.account(10).unwrap().available_credit_balance(), 0);
    assert_eq!(engine.account(50).unwrap().credits_posted, 730);
    assert_balanced(&engine, LEDGER_GOLD);
}

#[test]
fn void_or_tombstone_prevents_hanging_late_debit() {
    let mut engine = LedgerEngine::with_config(LedgerConfig {
        max_linked_chain: 64,
        cold_store_backed: true,
    });
    must_create_accounts(
        &mut engine,
        &[
            Account::new(1, LEDGER_GOLD, CODE_TREASURY, AccountFlags::NONE),
            user_account(10, LEDGER_GOLD),
        ],
        1_000,
    );
    fund_account(&mut engine, 1, 1, 10, 500, LEDGER_GOLD, 1_001);

    // 取消请求先于下注到达：冷库模式先返回 NeedColdLoad(900)，确认冷库也不存在后写墓碑。
    let mut void_req = Transfer::new(
        901,
        0,
        0,
        0,
        LEDGER_GOLD,
        TX_VOID,
        TransferFlags::VOID_OR_TOMBSTONE,
    );
    void_req.pending_id = 900;
    assert_eq!(
        engine.create_transfers(&[void_req], 1_002).0,
        vec![CreateTransferResult::NeedColdLoad(900)]
    );

    engine.mark_cold_transfer_absent(900);
    let (res, batch) = engine.create_transfers(&[void_req], 1_003);
    assert_eq!(res, vec![CreateTransferResult::VoidedNoop]);
    assert_eq!(batch.tombstones.len(), 1);
    assert!(engine.has_tombstone(900));
    // 重放同 ID 取消单严格幂等。
    assert_eq!(
        engine.create_transfers(&[void_req], 1_004).0,
        vec![CreateTransferResult::Exists]
    );

    // 迟到的正向下注单（id = 900）被墓碑拦截，资金零变动。
    let late_bet = Transfer::new(900, 10, 1, 100, LEDGER_GOLD, TX_BET, TransferFlags::NONE);
    assert_eq!(
        engine.create_transfers(&[late_bet], 1_005).0,
        vec![CreateTransferResult::BlockedByTombstone]
    );
    assert_eq!(engine.account(10).unwrap().available_credit_balance(), 500);

    // 对已入账原单执行 VOID_OR_TOMBSTONE 冲正，再重复冲正返回 VoidTargetAlreadyVoided。
    let bet_ok = Transfer::new(910, 10, 1, 80, LEDGER_GOLD, TX_BET, TransferFlags::NONE);
    engine.create_transfers(&[bet_ok], 1_006);
    assert_eq!(engine.account(10).unwrap().available_credit_balance(), 420);

    let mut rev = Transfer::new(
        911,
        0,
        0,
        0,
        LEDGER_GOLD,
        TX_VOID,
        TransferFlags::VOID_OR_TOMBSTONE,
    );
    rev.pending_id = 910;
    assert_eq!(
        engine.create_transfers(&[rev], 1_007).0,
        vec![CreateTransferResult::Ok {
            effective_amount: 80
        }]
    );
    assert_eq!(engine.account(10).unwrap().available_credit_balance(), 500);

    let mut rev_again = rev;
    rev_again.id = 912;
    assert_eq!(
        engine.create_transfers(&[rev_again], 1_008).0,
        vec![CreateTransferResult::VoidTargetAlreadyVoided]
    );
    assert_balanced(&engine, LEDGER_GOLD);
}

#[test]
fn linked_chain_open_and_max_length_guards() {
    let mut engine = LedgerEngine::with_config(LedgerConfig {
        max_linked_chain: 2,
        cold_store_backed: false,
    });
    must_create_accounts(
        &mut engine,
        &[
            Account::new(1, LEDGER_GOLD, CODE_TREASURY, AccountFlags::NONE),
            user_account(10, LEDGER_GOLD),
        ],
        1_000,
    );
    // 末尾仍带 LINKED 的未闭合链返回 LinkedChainOpen。
    let open = [Transfer::new(
        1,
        1,
        10,
        10,
        LEDGER_GOLD,
        TX_WIN,
        TransferFlags::LINKED,
    )];
    assert_eq!(
        engine.create_transfers(&open, 1_001).0,
        vec![CreateTransferResult::LinkedChainOpen]
    );

    // 超过 max_linked_chain(2) 的 3 条链返回 LinkedChainTooLong。
    let too_long = [
        Transfer::new(2, 1, 10, 10, LEDGER_GOLD, TX_WIN, TransferFlags::LINKED),
        Transfer::new(3, 1, 10, 10, LEDGER_GOLD, TX_WIN, TransferFlags::LINKED),
        Transfer::new(4, 1, 10, 10, LEDGER_GOLD, TX_WIN, TransferFlags::NONE),
    ];
    assert_eq!(
        engine.create_transfers(&too_long, 1_002).0,
        vec![
            CreateTransferResult::LinkedChainTooLong,
            CreateTransferResult::LinkedChainTooLong,
            CreateTransferResult::LinkedChainTooLong,
        ]
    );
    assert_balanced(&engine, LEDGER_GOLD);
}

#[test]
fn session_ledger_multiplayer_settlement_round_trip() {
    let mut engine = LedgerEngine::new();
    must_create_accounts(
        &mut engine,
        &[
            Account::new(1, LEDGER_GOLD, CODE_TREASURY, AccountFlags::NONE),
            Account::new(50, LEDGER_GOLD, CODE_ESCROW, AccountFlags::NONE),
            user_account(101, LEDGER_GOLD),
            user_account(102, LEDGER_GOLD),
            user_account(103, LEDGER_GOLD),
        ],
        1_000,
    );
    fund_account(&mut engine, 1, 1, 101, 1_000, LEDGER_GOLD, 1_001);
    fund_account(&mut engine, 2, 1, 102, 1_000, LEDGER_GOLD, 1_001);
    fund_account(&mut engine, 3, 1, 103, 1_000, LEDGER_GOLD, 1_001);

    // 三人各带入 500 到房间托管户 50。
    let buy_ins = [
        Transfer::new(
            10,
            101,
            50,
            500,
            LEDGER_GOLD,
            TX_SETTLE,
            TransferFlags::LINKED,
        ),
        Transfer::new(
            11,
            102,
            50,
            500,
            LEDGER_GOLD,
            TX_SETTLE,
            TransferFlags::LINKED,
        ),
        Transfer::new(
            12,
            103,
            50,
            500,
            LEDGER_GOLD,
            TX_SETTLE,
            TransferFlags::NONE,
        ),
    ];
    engine.create_transfers(&buy_ins, 1_002);

    let mut session = SessionLedger::new(888, LEDGER_GOLD);
    session.buy_in(101, 500).unwrap();
    session.buy_in(102, 500).unwrap();
    session.buy_in(103, 500).unwrap();

    // 局内高频零延迟划转 + 破产保护截断划转。
    session.transfer(101, 102, 300).unwrap();
    session.transfer(103, 102, 150).unwrap();
    let capped = session.transfer_up_to(101, 103, 500).unwrap();
    assert_eq!(capped, 200);
    assert!(session.is_conserved());

    let cp = session.checkpoint(2_000);
    assert_eq!(cp.total_balance, 1_500);

    let entries = session.settle().unwrap();
    assert_eq!(entries.len(), 3);
    assert_eq!(entries[0].net_delta, -500);
    assert_eq!(entries[1].net_delta, 450);
    assert_eq!(entries[2].net_delta, 50);
    assert_eq!(
        session.transfer(102, 101, 10),
        Err(SessionError::AlreadySettled)
    );

    // 生成原子回写流水退回主账本，验证托管户归零且全库试算平衡。
    let payouts = session.build_payout_transfers(50, 100, TX_SETTLE).unwrap();
    assert_eq!(payouts.len(), 2);
    let (res, _) = engine.create_transfers(&payouts, 2_001);
    assert!(res.iter().all(CreateTransferResult::is_committed));
    assert_eq!(engine.account(50).unwrap().posted_credit_balance(), 0);
    assert_eq!(engine.account(101).unwrap().available_credit_balance(), 500);
    assert_eq!(
        engine.account(102).unwrap().available_credit_balance(),
        1_450
    );
    assert_eq!(
        engine.account(103).unwrap().available_credit_balance(),
        1_050
    );
    assert_balanced(&engine, LEDGER_GOLD);
}
