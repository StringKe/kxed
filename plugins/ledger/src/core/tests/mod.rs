//! Sans-I/O 复式账本内核单元测试套件：覆盖金融、虚拟币与游戏三类场景。

mod crypto;
mod finance;
mod game;
mod invariants;
mod policy_cold;

use super::{
    Account, AccountFlags, CreateAccountResult, CreateTransferResult, LedgerEngine, Transfer,
    TransferFlags,
};

pub(super) const LEDGER_USD: u32 = 1;
pub(super) const LEDGER_USDT: u32 = 101;
pub(super) const LEDGER_ETH: u32 = 102;
pub(super) const LEDGER_GOLD: u32 = 201;

pub(super) const CODE_TREASURY: u16 = 1;
pub(super) const CODE_USER: u16 = 10;
pub(super) const CODE_MERCHANT: u16 = 20;
pub(super) const CODE_FEE: u16 = 30;
pub(super) const CODE_DEBT: u16 = 40;
pub(super) const CODE_ESCROW: u16 = 50;
pub(super) const CODE_BONUS: u16 = 60;
pub(super) const CODE_JACKPOT: u16 = 70;

pub(super) const TX_MINT: u16 = 100;
pub(super) const TX_PAY: u16 = 101;
pub(super) const TX_FEE: u16 = 102;
pub(super) const TX_AUTH: u16 = 103;
pub(super) const TX_CAPTURE: u16 = 104;
pub(super) const TX_VOID: u16 = 105;
pub(super) const TX_REFUND: u16 = 106;
pub(super) const TX_SWAP: u16 = 201;
pub(super) const TX_BET: u16 = 301;
pub(super) const TX_WIN: u16 = 302;
pub(super) const TX_SETTLE: u16 = 303;

pub(super) fn must_create_accounts(engine: &mut LedgerEngine, accounts: &[Account], now_ms: u64) {
    let (res, _) = engine.create_accounts(accounts, now_ms);
    assert!(
        res.iter().all(|r| *r == CreateAccountResult::Ok),
        "create_accounts failed: {res:?}"
    );
}

pub(super) fn fund_account(
    engine: &mut LedgerEngine,
    tx_id: u128,
    treasury_id: u128,
    user_id: u128,
    amount: u128,
    ledger: u32,
    now_ms: u64,
) {
    let tx = Transfer::new(
        tx_id,
        treasury_id,
        user_id,
        amount,
        ledger,
        TX_MINT,
        TransferFlags::NONE,
    );
    let (res, _) = engine.create_transfers(&[tx], now_ms);
    assert_eq!(
        res,
        vec![CreateTransferResult::Ok {
            effective_amount: amount
        }]
    );
}

pub(super) fn assert_balanced(engine: &LedgerEngine, ledger: u32) {
    let tb = engine.trial_balance(ledger);
    assert!(tb.balanced, "ledger {ledger} unbalanced: {tb:?}");
}

pub(super) fn user_account(id: u128, ledger: u32) -> Account {
    Account::new(
        id,
        ledger,
        CODE_USER,
        AccountFlags::DEBITS_MUST_NOT_EXCEED_CREDITS,
    )
}
