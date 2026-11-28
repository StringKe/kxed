//! 引擎内部存储态与原子链事务暂存层（overlay）。

use std::collections::{BTreeMap, HashMap, HashSet};

use serde::{Deserialize, Serialize};

use super::super::account::Account;
use super::super::result::{CommittedBatch, CommittedTransfer, ResolvedPending, TombstoneRecord};
use super::super::transfer::{Transfer, TransferStatus};

/// 预留单（`PENDING`）的当前状态。
#[derive(Copy, Clone, Debug, Eq, PartialEq, Serialize, Deserialize)]
pub enum PendingState {
    NotPending,
    Open { expires_at_ms: Option<u64> },
    Posted,
    Voided,
}

/// 内存热窗口与冷加载注入共用的单据存储记录。
#[derive(Copy, Clone, Debug, Eq, PartialEq, Serialize, Deserialize)]
pub struct StoredTransfer {
    pub transfer: Transfer,
    pub effective_amount: u128,
    pub status: TransferStatus,
    pub pending_state: PendingState,
    pub voided: bool,
}

impl StoredTransfer {
    pub const fn is_posted_original(&self) -> bool {
        matches!(
            self.status,
            TransferStatus::Posted | TransferStatus::PostedFromPending
        )
    }

    /// 幂等请求比对：解析态单据允许请求中填 0 账户匹配已解析的真实账户。
    pub const fn matches_request(&self, req: &Transfer) -> bool {
        let base_eq = self.transfer.id == req.id
            && self.transfer.amount == req.amount
            && self.transfer.pending_id == req.pending_id
            && self.transfer.timeout_ms == req.timeout_ms
            && self.transfer.ledger == req.ledger
            && self.transfer.code == req.code
            && self.transfer.flags.bits() == req.flags.bits()
            && self.transfer.user_data_128 == req.user_data_128
            && self.transfer.user_data_64 == req.user_data_64
            && self.transfer.user_data_32 == req.user_data_32;
        if !base_eq {
            return false;
        }
        let allows_inherited_zero = matches!(
            self.status,
            TransferStatus::PostedFromPending
                | TransferStatus::VoidedPending
                | TransferStatus::VoidedOriginal
        );
        let debit_ok = self.transfer.debit_account_id == req.debit_account_id
            || (allows_inherited_zero && req.debit_account_id == 0);
        let credit_ok = self.transfer.credit_account_id == req.credit_account_id
            || (allows_inherited_zero && req.credit_account_id == 0);
        debit_ok && credit_ok
    }
}

/// `LINKED` 原子链执行期间的写时复制暂存层；链失败时直接丢弃，零状态泄漏。
pub(super) struct ChainOverlay<'a> {
    base_accounts: &'a HashMap<u128, Account>,
    base_transfers: &'a HashMap<u128, StoredTransfer>,
    base_tombstones: &'a HashMap<u128, TombstoneRecord>,
    base_refunds: &'a HashMap<u128, u128>,
    cold_absent: &'a HashSet<u128>,
    pub(super) accounts: HashMap<u128, Account>,
    pub(super) transfers: HashMap<u128, StoredTransfer>,
    pub(super) tombstones: HashMap<u128, TombstoneRecord>,
    pub(super) refunds: HashMap<u128, u128>,
    pub(super) committed_transfers: Vec<CommittedTransfer>,
    pub(super) new_tombstones: Vec<TombstoneRecord>,
    pub(super) refund_deltas: BTreeMap<u128, u128>,
    pub(super) resolved_pendings: Vec<ResolvedPending>,
}

impl<'a> ChainOverlay<'a> {
    pub(super) fn new(
        base_accounts: &'a HashMap<u128, Account>,
        base_transfers: &'a HashMap<u128, StoredTransfer>,
        base_tombstones: &'a HashMap<u128, TombstoneRecord>,
        base_refunds: &'a HashMap<u128, u128>,
        cold_absent: &'a HashSet<u128>,
    ) -> Self {
        Self {
            base_accounts,
            base_transfers,
            base_tombstones,
            base_refunds,
            cold_absent,
            accounts: HashMap::new(),
            transfers: HashMap::new(),
            tombstones: HashMap::new(),
            refunds: HashMap::new(),
            committed_transfers: Vec::new(),
            new_tombstones: Vec::new(),
            refund_deltas: BTreeMap::new(),
            resolved_pendings: Vec::new(),
        }
    }

    pub(super) fn get_account(&self, id: u128) -> Option<Account> {
        self.accounts
            .get(&id)
            .or_else(|| self.base_accounts.get(&id))
            .copied()
    }

    pub(super) fn get_transfer(&self, id: u128) -> Option<StoredTransfer> {
        self.transfers
            .get(&id)
            .or_else(|| self.base_transfers.get(&id))
            .copied()
    }

    pub(super) fn has_tombstone(&self, target_id: u128) -> bool {
        self.tombstones.contains_key(&target_id) || self.base_tombstones.contains_key(&target_id)
    }

    pub(super) fn refunded_total(&self, original_id: u128) -> u128 {
        self.refunds
            .get(&original_id)
            .or_else(|| self.base_refunds.get(&original_id))
            .copied()
            .unwrap_or(0)
    }

    pub(super) fn is_known_cold_absent(&self, transfer_id: u128) -> bool {
        self.cold_absent.contains(&transfer_id)
    }

    pub(super) fn put_account(&mut self, account: Account) {
        self.accounts.insert(account.id, account);
    }

    pub(super) fn put_transfer(&mut self, stored: StoredTransfer, record_in_batch: bool) {
        if record_in_batch {
            self.committed_transfers.push(CommittedTransfer {
                transfer: stored.transfer,
                effective_amount: stored.effective_amount,
                status: stored.status,
            });
        }
        self.transfers.insert(stored.transfer.id, stored);
    }

    pub(super) fn update_transfer(&mut self, stored: StoredTransfer) {
        self.transfers.insert(stored.transfer.id, stored);
    }

    pub(super) fn put_tombstone(&mut self, record: TombstoneRecord) {
        self.tombstones.insert(record.target_transfer_id, record);
        self.new_tombstones.push(record);
    }

    pub(super) fn put_refund_total(&mut self, original_id: u128, total: u128) {
        self.refunds.insert(original_id, total);
        self.refund_deltas.insert(original_id, total);
    }

    pub(super) fn push_resolved_pending(&mut self, resolved: ResolvedPending) {
        self.resolved_pendings.push(resolved);
    }

    pub(super) fn into_delta(self) -> OverlayDelta {
        OverlayDelta {
            accounts: self.accounts,
            transfers: self.transfers,
            tombstones: self.tombstones,
            refunds: self.refunds,
            committed_transfers: self.committed_transfers,
            new_tombstones: self.new_tombstones,
            refund_deltas: self.refund_deltas,
            resolved_pendings: self.resolved_pendings,
        }
    }
}

/// 剥离对主状态机借用后的原子链提交增量。
pub(super) struct OverlayDelta {
    accounts: HashMap<u128, Account>,
    transfers: HashMap<u128, StoredTransfer>,
    tombstones: HashMap<u128, TombstoneRecord>,
    refunds: HashMap<u128, u128>,
    committed_transfers: Vec<CommittedTransfer>,
    new_tombstones: Vec<TombstoneRecord>,
    refund_deltas: BTreeMap<u128, u128>,
    resolved_pendings: Vec<ResolvedPending>,
}

/// 将单条成功链的暂存变更合并到主状态机与当前批次增量。
#[allow(clippy::too_many_arguments)]
pub(super) fn merge_delta(
    delta: OverlayDelta,
    accounts: &mut HashMap<u128, Account>,
    transfers: &mut HashMap<u128, StoredTransfer>,
    tombstones: &mut HashMap<u128, TombstoneRecord>,
    refunds: &mut HashMap<u128, u128>,
    cold_absent: &mut HashSet<u128>,
    touched_accounts: &mut BTreeMap<u128, Account>,
    batch_refunds: &mut BTreeMap<u128, u128>,
    batch: &mut CommittedBatch,
) {
    for (id, acc) in delta.accounts {
        accounts.insert(id, acc);
        touched_accounts.insert(id, acc);
    }
    for (id, tx) in delta.transfers {
        cold_absent.remove(&id);
        transfers.insert(id, tx);
    }
    for (id, tomb) in delta.tombstones {
        tombstones.insert(id, tomb);
    }
    for (id, total) in delta.refunds {
        refunds.insert(id, total);
    }
    batch.transfers.extend(delta.committed_transfers);
    batch.tombstones.extend(delta.new_tombstones);
    for (original_transfer_id, refunded_total) in delta.refund_deltas {
        batch_refunds.insert(original_transfer_id, refunded_total);
    }
    batch.resolved_pendings.extend(delta.resolved_pendings);
}
