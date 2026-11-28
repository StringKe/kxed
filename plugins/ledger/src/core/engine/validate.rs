//! 账户与转账的静态合法性校验、`LINKED` 原子链切分及账户/策略预检。

use super::super::account::{Account, AccountFlags};
use super::super::policy::LedgerPolicy;
use super::super::result::{CreateAccountResult, CreateTransferResult};
use super::super::transfer::{Transfer, TransferFlags};

/// 校验账户创建请求的静态不变量。
pub(super) fn validate_account_create(account: &Account) -> Result<(), CreateAccountResult> {
    if account.id == 0 {
        return Err(CreateAccountResult::InvalidId);
    }
    if account.ledger == 0 {
        return Err(CreateAccountResult::InvalidLedger);
    }
    if account.code == 0 {
        return Err(CreateAccountResult::InvalidCode);
    }
    if account.flags.has_unknown_bits() {
        return Err(CreateAccountResult::InvalidFlags);
    }
    if account
        .flags
        .contains(AccountFlags::DEBITS_MUST_NOT_EXCEED_CREDITS)
        && account
            .flags
            .contains(AccountFlags::CREDITS_MUST_NOT_EXCEED_DEBITS)
    {
        return Err(CreateAccountResult::MutuallyExclusiveFlags);
    }
    if account.flags.contains(AccountFlags::CLOSED) {
        return Err(CreateAccountResult::ClosedOnCreate);
    }
    if account.debits_pending != 0
        || account.debits_posted != 0
        || account.credits_pending != 0
        || account.credits_posted != 0
    {
        return Err(CreateAccountResult::NonZeroInitialBalance);
    }
    Ok(())
}

/// 校验转账请求的静态字段与标志位组合约束。
pub(super) fn validate_transfer_static(transfer: &Transfer) -> Result<(), CreateTransferResult> {
    if transfer.id == 0 {
        return Err(CreateTransferResult::InvalidId);
    }
    if transfer.ledger == 0 {
        return Err(CreateTransferResult::InvalidLedger);
    }
    if transfer.code == 0 {
        return Err(CreateTransferResult::InvalidCode);
    }
    if transfer.flags.has_unknown_bits() {
        return Err(CreateTransferResult::InvalidFlags);
    }
    if transfer.flags.primary_action_count() > 1 {
        return Err(CreateTransferResult::MutuallyExclusiveFlags);
    }

    let flags = transfer.flags;
    let is_pending = flags.contains(TransferFlags::PENDING);
    let is_post = flags.contains(TransferFlags::POST_PENDING);
    let is_void_pending = flags.contains(TransferFlags::VOID_PENDING);
    let is_refund = flags.contains(TransferFlags::REFUND);
    let is_void_or_tomb = flags.contains(TransferFlags::VOID_OR_TOMBSTONE);
    let needs_pending_id = is_post || is_void_pending || is_refund || is_void_or_tomb;

    if transfer.timeout_ms != 0 && !is_pending {
        return Err(CreateTransferResult::TimeoutRequiresPending);
    }
    if needs_pending_id {
        if transfer.pending_id == 0 {
            return Err(CreateTransferResult::PendingIdRequired);
        }
    } else if transfer.pending_id != 0 {
        return Err(CreateTransferResult::PendingIdMustBeZero);
    }

    // `POST_PENDING` / `VOID_PENDING` / `VOID_OR_TOMBSTONE` 允许账户或金额填 0 以从原单继承。
    if !is_post && !is_void_pending && !is_void_or_tomb {
        if transfer.debit_account_id == 0
            || transfer.credit_account_id == 0
            || transfer.debit_account_id == transfer.credit_account_id
        {
            return Err(CreateTransferResult::SameAccount);
        }
        if transfer.amount == 0 {
            return Err(CreateTransferResult::ZeroAmount);
        }
    } else if transfer.debit_account_id != 0
        && transfer.credit_account_id != 0
        && transfer.debit_account_id == transfer.credit_account_id
    {
        return Err(CreateTransferResult::SameAccount);
    }

    if (is_post || is_void_pending || is_void_or_tomb)
        && flags.has_any(TransferFlags::BALANCING_DEBIT | TransferFlags::BALANCING_CREDIT)
    {
        return Err(CreateTransferResult::MutuallyExclusiveFlags);
    }
    if is_pending && flags.has_any(TransferFlags::CLOSING_DEBIT | TransferFlags::CLOSING_CREDIT) {
        return Err(CreateTransferResult::MutuallyExclusiveFlags);
    }
    Ok(())
}

/// 校验借贷账户的币种域、生命周期状态与业务风控策略。
pub(super) fn validate_accounts_and_policy(
    transfer: &Transfer,
    debit: &Account,
    credit: &Account,
    allow_restricted_debit: bool,
    policy: &dyn LedgerPolicy,
) -> Result<(), CreateTransferResult> {
    if debit.id == credit.id {
        return Err(CreateTransferResult::SameAccount);
    }
    if debit.ledger != transfer.ledger || credit.ledger != transfer.ledger {
        return Err(CreateTransferResult::LedgerMismatch);
    }
    if debit.is_closed() || credit.is_closed() {
        return Err(CreateTransferResult::AccountClosed);
    }
    if debit.is_restricted() && !allow_restricted_debit {
        return Err(CreateTransferResult::AccountRestricted);
    }
    policy
        .validate_transfer(transfer, debit, credit)
        .map_err(CreateTransferResult::PolicyDenied)?;
    Ok(())
}

/// 将输入批次切分为若干独立单元或 `LINKED` 原子链的区间 `(start, end)`。
pub(super) fn split_linked_chains(batch: &[Transfer]) -> Vec<(usize, usize)> {
    let mut ranges = Vec::new();
    let mut start = 0;
    while start < batch.len() {
        let mut end = start;
        while end < batch.len() && batch[end].flags.contains(TransferFlags::LINKED) {
            end += 1;
        }
        if end < batch.len() {
            ranges.push((start, end + 1));
            start = end + 1;
        } else {
            ranges.push((start, batch.len()));
            break;
        }
    }
    ranges
}

/// 校验借贷双方余额约束（`DEBITS_MUST_NOT_EXCEED_CREDITS` 与 `CREDITS_MUST_NOT_EXCEED_DEBITS`）。
pub(super) fn check_account_caps(
    debit: &Account,
    credit: &Account,
) -> Result<(), CreateTransferResult> {
    match debit.violates_debits_cap() {
        None => return Err(CreateTransferResult::Overflow),
        Some(true) => return Err(CreateTransferResult::ExceedsCredits),
        Some(false) => {}
    }
    match debit.violates_credits_cap() {
        None => return Err(CreateTransferResult::Overflow),
        Some(true) => return Err(CreateTransferResult::ExceedsDebits),
        Some(false) => {}
    }
    match credit.violates_debits_cap() {
        None => return Err(CreateTransferResult::Overflow),
        Some(true) => return Err(CreateTransferResult::ExceedsCredits),
        Some(false) => {}
    }
    match credit.violates_credits_cap() {
        None => return Err(CreateTransferResult::Overflow),
        Some(true) => return Err(CreateTransferResult::ExceedsDebits),
        Some(false) => {}
    }
    Ok(())
}

/// 按 `BALANCING_DEBIT` / `BALANCING_CREDIT` 规则截断有效转账金额。
pub(super) fn resolve_balancing_amount(
    requested: u128,
    flags: TransferFlags,
    debit: &Account,
    credit: &Account,
) -> u128 {
    let mut effective = requested;
    if flags.contains(TransferFlags::BALANCING_DEBIT)
        && debit
            .flags
            .contains(AccountFlags::DEBITS_MUST_NOT_EXCEED_CREDITS)
    {
        effective = effective.min(debit.available_credit_balance());
    }
    if flags.contains(TransferFlags::BALANCING_CREDIT)
        && credit
            .flags
            .contains(AccountFlags::CREDITS_MUST_NOT_EXCEED_DEBITS)
    {
        effective = effective.min(credit.available_debit_balance());
    }
    effective
}

/// 如有 `CLOSING_DEBIT` / `CLOSING_CREDIT` 标志，仅在账户无未结清在途余额时同步关闭账户。
pub(super) fn apply_closing_flags(
    flags: TransferFlags,
    debit: &mut Account,
    credit: &mut Account,
) -> Result<(), CreateTransferResult> {
    if flags.contains(TransferFlags::CLOSING_DEBIT) {
        if debit.debits_pending != 0 || debit.credits_pending != 0 {
            return Err(CreateTransferResult::AccountHasPendingTransfers);
        }
        debit.flags.insert(AccountFlags::CLOSED);
    }
    if flags.contains(TransferFlags::CLOSING_CREDIT) {
        if credit.debits_pending != 0 || credit.credits_pending != 0 {
            return Err(CreateTransferResult::AccountHasPendingTransfers);
        }
        credit.flags.insert(AccountFlags::CLOSED);
    }
    Ok(())
}
