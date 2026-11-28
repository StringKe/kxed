//! 退款（`REFUND`）与冲正/防悬挂墓碑（`VOID_OR_TOMBSTONE`）状态迁移逻辑。

use super::super::policy::LedgerPolicy;
use super::super::result::{CreateTransferResult, ResolvedPending, TombstoneRecord};
use super::super::transfer::{Transfer, TransferStatus};
use super::state::{ChainOverlay, PendingState, StoredTransfer};
use super::validate::{
    apply_closing_flags, check_account_caps, resolve_balancing_amount, validate_accounts_and_policy,
};

/// 对已入账原单执行部分或全额退款，严格反向且防累计超退。
pub(super) fn apply_refund(
    overlay: &mut ChainOverlay<'_>,
    mut transfer: Transfer,
    now_ms: u64,
    cold_store_backed: bool,
    policy: &dyn LedgerPolicy,
) -> CreateTransferResult {
    let orig = match overlay.get_transfer(transfer.pending_id) {
        Some(stored) => stored,
        None => {
            if cold_store_backed && !overlay.is_known_cold_absent(transfer.pending_id) {
                return CreateTransferResult::NeedColdLoad(transfer.pending_id);
            }
            return CreateTransferResult::PendingTransferNotFound;
        }
    };
    if !orig.is_posted_original() || orig.voided {
        return CreateTransferResult::RefundTargetNotPosted;
    }
    if transfer.ledger != orig.transfer.ledger
        || transfer.debit_account_id != orig.transfer.credit_account_id
        || transfer.credit_account_id != orig.transfer.debit_account_id
    {
        return CreateTransferResult::RefundDirectionMismatch;
    }

    let mut debit = match overlay.get_account(transfer.debit_account_id) {
        Some(acc) => acc,
        None => return CreateTransferResult::DebitAccountNotFound,
    };
    let mut credit = match overlay.get_account(transfer.credit_account_id) {
        Some(acc) => acc,
        None => return CreateTransferResult::CreditAccountNotFound,
    };
    if let Err(err) = validate_accounts_and_policy(&transfer, &debit, &credit, true, policy) {
        return err;
    }

    let effective = resolve_balancing_amount(transfer.amount, transfer.flags, &debit, &credit);
    let already_refunded = overlay.refunded_total(orig.transfer.id);
    let new_total = match already_refunded.checked_add(effective) {
        Some(v) => v,
        None => return CreateTransferResult::Overflow,
    };
    if new_total > orig.effective_amount {
        return CreateTransferResult::ExceedsRefundableAmount;
    }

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

    overlay.put_account(debit);
    overlay.put_account(credit);
    overlay.put_refund_total(orig.transfer.id, new_total);
    overlay.put_transfer(
        StoredTransfer {
            transfer,
            effective_amount: effective,
            status: TransferStatus::Refunded,
            pending_state: PendingState::NotPending,
            voided: false,
        },
        true,
    );
    CreateTransferResult::Ok {
        effective_amount: effective,
    }
}

/// 冲正目标原单；若原单不存在则写入防悬挂墓碑并返回 `VoidedNoop`。
pub(super) fn apply_void_or_tombstone(
    overlay: &mut ChainOverlay<'_>,
    mut transfer: Transfer,
    now_ms: u64,
    cold_store_backed: bool,
    policy: &dyn LedgerPolicy,
) -> CreateTransferResult {
    let target_id = transfer.pending_id;
    let Some(mut orig) = overlay.get_transfer(target_id) else {
        if cold_store_backed && !overlay.is_known_cold_absent(target_id) {
            return CreateTransferResult::NeedColdLoad(target_id);
        }
        transfer.timestamp = now_ms;
        if !overlay.has_tombstone(target_id) {
            overlay.put_tombstone(TombstoneRecord {
                target_transfer_id: target_id,
                void_transfer_id: transfer.id,
                timestamp_ms: now_ms,
            });
        }
        overlay.put_transfer(
            StoredTransfer {
                transfer,
                effective_amount: 0,
                status: TransferStatus::Tombstone,
                pending_state: PendingState::NotPending,
                voided: false,
            },
            true,
        );
        return CreateTransferResult::VoidedNoop;
    };

    if orig.transfer.ledger != transfer.ledger {
        return CreateTransferResult::LedgerMismatch;
    }

    match orig.pending_state {
        PendingState::Open { .. } => {
            return void_open_pending(overlay, transfer, orig, now_ms, policy);
        }
        PendingState::Voided => return CreateTransferResult::VoidTargetAlreadyVoided,
        PendingState::Posted | PendingState::NotPending => {}
    }

    if orig.voided {
        return CreateTransferResult::VoidTargetAlreadyVoided;
    }
    if !orig.is_posted_original() {
        return CreateTransferResult::VoidTargetNotVoidable;
    }
    if overlay.refunded_total(orig.transfer.id) > 0 {
        return CreateTransferResult::VoidTargetHasRefunds;
    }

    let rev_debit_id = orig.transfer.credit_account_id;
    let rev_credit_id = orig.transfer.debit_account_id;
    if (transfer.debit_account_id != 0 && transfer.debit_account_id != rev_debit_id)
        || (transfer.credit_account_id != 0 && transfer.credit_account_id != rev_credit_id)
        || (transfer.amount != 0 && transfer.amount != orig.effective_amount)
    {
        return CreateTransferResult::PendingTransferMismatch;
    }

    let mut debit = match overlay.get_account(rev_debit_id) {
        Some(acc) => acc,
        None => return CreateTransferResult::DebitAccountNotFound,
    };
    let mut credit = match overlay.get_account(rev_credit_id) {
        Some(acc) => acc,
        None => return CreateTransferResult::CreditAccountNotFound,
    };
    transfer.debit_account_id = rev_debit_id;
    transfer.credit_account_id = rev_credit_id;
    if let Err(err) = validate_accounts_and_policy(&transfer, &debit, &credit, true, policy) {
        return err;
    }

    let amount = orig.effective_amount;
    debit.debits_posted = match debit.debits_posted.checked_add(amount) {
        Some(v) => v,
        None => return CreateTransferResult::Overflow,
    };
    credit.credits_posted = match credit.credits_posted.checked_add(amount) {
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
    orig.voided = true;

    overlay.put_account(debit);
    overlay.put_account(credit);
    overlay.update_transfer(orig);
    overlay.put_transfer(
        StoredTransfer {
            transfer,
            effective_amount: amount,
            status: TransferStatus::VoidedOriginal,
            pending_state: PendingState::NotPending,
            voided: false,
        },
        true,
    );
    CreateTransferResult::Ok {
        effective_amount: amount,
    }
}

fn void_open_pending(
    overlay: &mut ChainOverlay<'_>,
    mut transfer: Transfer,
    mut orig: StoredTransfer,
    now_ms: u64,
    policy: &dyn LedgerPolicy,
) -> CreateTransferResult {
    let debit_id = orig.transfer.debit_account_id;
    let credit_id = orig.transfer.credit_account_id;
    if (transfer.debit_account_id != 0 && transfer.debit_account_id != debit_id)
        || (transfer.credit_account_id != 0 && transfer.credit_account_id != credit_id)
        || (transfer.amount != 0 && transfer.amount != orig.effective_amount)
    {
        return CreateTransferResult::PendingTransferMismatch;
    }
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
    orig.voided = true;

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
