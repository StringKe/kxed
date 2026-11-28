//! 普通入账与两阶段预留（`PENDING` / `POST_PENDING` / `VOID_PENDING`）状态迁移逻辑。

use super::super::policy::LedgerPolicy;
use super::super::result::{CreateTransferResult, ResolvedPending};
use super::super::transfer::{Transfer, TransferFlags, TransferStatus};
use super::state::{ChainOverlay, PendingState, StoredTransfer};
use super::validate::{
    apply_closing_flags, check_account_caps, resolve_balancing_amount, validate_accounts_and_policy,
};

/// 执行普通直接入账或 `PENDING` 冻结预留。
pub(super) fn apply_direct_or_pending(
    overlay: &mut ChainOverlay<'_>,
    mut transfer: Transfer,
    now_ms: u64,
    policy: &dyn LedgerPolicy,
) -> CreateTransferResult {
    let mut debit = match overlay.get_account(transfer.debit_account_id) {
        Some(acc) => acc,
        None => return CreateTransferResult::DebitAccountNotFound,
    };
    let mut credit = match overlay.get_account(transfer.credit_account_id) {
        Some(acc) => acc,
        None => return CreateTransferResult::CreditAccountNotFound,
    };
    if let Err(err) = validate_accounts_and_policy(&transfer, &debit, &credit, false, policy) {
        return err;
    }

    let effective = resolve_balancing_amount(transfer.amount, transfer.flags, &debit, &credit);
    let is_pending = transfer.flags.contains(TransferFlags::PENDING);

    if is_pending {
        debit.debits_pending = match debit.debits_pending.checked_add(effective) {
            Some(v) => v,
            None => return CreateTransferResult::Overflow,
        };
        credit.credits_pending = match credit.credits_pending.checked_add(effective) {
            Some(v) => v,
            None => return CreateTransferResult::Overflow,
        };
    } else {
        debit.debits_posted = match debit.debits_posted.checked_add(effective) {
            Some(v) => v,
            None => return CreateTransferResult::Overflow,
        };
        credit.credits_posted = match credit.credits_posted.checked_add(effective) {
            Some(v) => v,
            None => return CreateTransferResult::Overflow,
        };
    }

    if let Err(err) = check_account_caps(&debit, &credit) {
        return err;
    }

    if let Err(err) = apply_closing_flags(transfer.flags, &mut debit, &mut credit) {
        return err;
    }
    transfer.timestamp = now_ms;

    let (status, pending_state) = if is_pending {
        let expires_at_ms = if transfer.timeout_ms == 0 {
            None
        } else {
            match now_ms.checked_add(u64::from(transfer.timeout_ms)) {
                Some(ts) => Some(ts),
                None => return CreateTransferResult::Overflow,
            }
        };
        (
            TransferStatus::Pending { expires_at_ms },
            PendingState::Open { expires_at_ms },
        )
    } else {
        (TransferStatus::Posted, PendingState::NotPending)
    };

    overlay.put_account(debit);
    overlay.put_account(credit);
    overlay.put_transfer(
        StoredTransfer {
            transfer,
            effective_amount: effective,
            status,
            pending_state,
            voided: false,
        },
        true,
    );
    CreateTransferResult::Ok {
        effective_amount: effective,
    }
}

/// 核销预留单（`POST_PENDING`），`amount <= pending.amount` 时自动释放多余冻结额。
pub(super) fn apply_post_pending(
    overlay: &mut ChainOverlay<'_>,
    mut transfer: Transfer,
    now_ms: u64,
    cold_store_backed: bool,
    policy: &dyn LedgerPolicy,
) -> CreateTransferResult {
    let mut orig = match overlay.get_transfer(transfer.pending_id) {
        Some(stored) => stored,
        None => {
            if cold_store_backed && !overlay.is_known_cold_absent(transfer.pending_id) {
                return CreateTransferResult::NeedColdLoad(transfer.pending_id);
            }
            return CreateTransferResult::PendingTransferNotFound;
        }
    };

    let expires_at_ms = match orig.pending_state {
        PendingState::Open { expires_at_ms } => expires_at_ms,
        PendingState::NotPending => return CreateTransferResult::PendingTransferMismatch,
        PendingState::Posted | PendingState::Voided => {
            return CreateTransferResult::PendingTransferAlreadyResolved;
        }
    };
    if let Some(exp) = expires_at_ms {
        if now_ms >= exp {
            return CreateTransferResult::PendingTransferExpired;
        }
    }

    if let Err(err) = check_pending_binding(&transfer, &orig) {
        return err;
    }

    let debit_id = orig.transfer.debit_account_id;
    let credit_id = orig.transfer.credit_account_id;
    let effective = if transfer.amount == 0 {
        orig.effective_amount
    } else if transfer.amount > orig.effective_amount {
        return CreateTransferResult::ExceedsPendingAmount;
    } else {
        transfer.amount
    };

    let mut debit = match overlay.get_account(debit_id) {
        Some(acc) => acc,
        None => return CreateTransferResult::DebitAccountNotFound,
    };
    let mut credit = match overlay.get_account(credit_id) {
        Some(acc) => acc,
        None => return CreateTransferResult::CreditAccountNotFound,
    };
    transfer.debit_account_id = debit_id;
    transfer.credit_account_id = credit_id;
    if let Err(err) = validate_accounts_and_policy(&transfer, &debit, &credit, true, policy) {
        return err;
    }

    debit.debits_pending = match debit.debits_pending.checked_sub(orig.effective_amount) {
        Some(v) => v,
        None => return CreateTransferResult::Overflow,
    };
    credit.credits_pending = match credit.credits_pending.checked_sub(orig.effective_amount) {
        Some(v) => v,
        None => return CreateTransferResult::Overflow,
    };
    debit.debits_posted = match debit.debits_posted.checked_add(effective) {
        Some(v) => v,
        None => return CreateTransferResult::Overflow,
    };
    credit.credits_posted = match credit.credits_posted.checked_add(effective) {
        Some(v) => v,
        None => return CreateTransferResult::Overflow,
    };
    if let Err(err) = check_account_caps(&debit, &credit) {
        return err;
    }

    if let Err(err) = apply_closing_flags(transfer.flags, &mut debit, &mut credit) {
        return err;
    }
    transfer.timestamp = now_ms;
    orig.pending_state = PendingState::Posted;

    overlay.put_account(debit);
    overlay.put_account(credit);
    overlay.update_transfer(orig);
    overlay.put_transfer(
        StoredTransfer {
            transfer,
            effective_amount: effective,
            status: TransferStatus::PostedFromPending,
            pending_state: PendingState::NotPending,
            voided: false,
        },
        true,
    );
    overlay.push_resolved_pending(ResolvedPending {
        pending_transfer_id: orig.transfer.id,
        resolver_transfer_id: transfer.id,
        posted: true,
        effective_amount: effective,
    });
    CreateTransferResult::Ok {
        effective_amount: effective,
    }
}

/// 全额取消预留单（`VOID_PENDING`），允许在预留超时后释放冻结挂账。
pub(super) fn apply_void_pending(
    overlay: &mut ChainOverlay<'_>,
    mut transfer: Transfer,
    now_ms: u64,
    cold_store_backed: bool,
    policy: &dyn LedgerPolicy,
) -> CreateTransferResult {
    let mut orig = match overlay.get_transfer(transfer.pending_id) {
        Some(stored) => stored,
        None => {
            if cold_store_backed && !overlay.is_known_cold_absent(transfer.pending_id) {
                return CreateTransferResult::NeedColdLoad(transfer.pending_id);
            }
            return CreateTransferResult::PendingTransferNotFound;
        }
    };
    match orig.pending_state {
        PendingState::Open { .. } => {}
        PendingState::NotPending => return CreateTransferResult::PendingTransferMismatch,
        PendingState::Posted | PendingState::Voided => {
            return CreateTransferResult::PendingTransferAlreadyResolved;
        }
    }
    if let Err(err) = check_pending_binding(&transfer, &orig) {
        return err;
    }
    if transfer.amount != 0 && transfer.amount != orig.effective_amount {
        return CreateTransferResult::PendingTransferMismatch;
    }

    let debit_id = orig.transfer.debit_account_id;
    let credit_id = orig.transfer.credit_account_id;
    let mut debit = match overlay.get_account(debit_id) {
        Some(acc) => acc,
        None => return CreateTransferResult::DebitAccountNotFound,
    };
    let mut credit = match overlay.get_account(credit_id) {
        Some(acc) => acc,
        None => return CreateTransferResult::CreditAccountNotFound,
    };
    transfer.debit_account_id = debit_id;
    transfer.credit_account_id = credit_id;
    if let Err(err) = validate_accounts_and_policy(&transfer, &debit, &credit, true, policy) {
        return err;
    }

    debit.debits_pending = match debit.debits_pending.checked_sub(orig.effective_amount) {
        Some(v) => v,
        None => return CreateTransferResult::Overflow,
    };
    credit.credits_pending = match credit.credits_pending.checked_sub(orig.effective_amount) {
        Some(v) => v,
        None => return CreateTransferResult::Overflow,
    };

    if let Err(err) = apply_closing_flags(transfer.flags, &mut debit, &mut credit) {
        return err;
    }
    transfer.timestamp = now_ms;
    orig.pending_state = PendingState::Voided;

    overlay.put_account(debit);
    overlay.put_account(credit);
    overlay.update_transfer(orig);
    overlay.put_transfer(
        StoredTransfer {
            transfer,
            effective_amount: orig.effective_amount,
            status: TransferStatus::VoidedPending,
            pending_state: PendingState::NotPending,
            voided: false,
        },
        true,
    );
    overlay.push_resolved_pending(ResolvedPending {
        pending_transfer_id: orig.transfer.id,
        resolver_transfer_id: transfer.id,
        posted: false,
        effective_amount: orig.effective_amount,
    });
    CreateTransferResult::Ok {
        effective_amount: orig.effective_amount,
    }
}

fn check_pending_binding(
    transfer: &Transfer,
    orig: &StoredTransfer,
) -> Result<(), CreateTransferResult> {
    if transfer.ledger != orig.transfer.ledger {
        return Err(CreateTransferResult::LedgerMismatch);
    }
    if transfer.debit_account_id != 0 && transfer.debit_account_id != orig.transfer.debit_account_id
    {
        return Err(CreateTransferResult::PendingTransferMismatch);
    }
    if transfer.credit_account_id != 0
        && transfer.credit_account_id != orig.transfer.credit_account_id
    {
        return Err(CreateTransferResult::PendingTransferMismatch);
    }
    Ok(())
}
