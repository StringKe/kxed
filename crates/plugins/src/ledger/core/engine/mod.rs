//! Sans-I/O 复式账本核心状态机：批量提交、`LINKED` 原子链、冷单回查与试算平衡。

mod apply;
mod recovery;
mod reversal;
mod state;
mod validate;

use std::collections::{BTreeMap, HashMap, HashSet};

use super::account::Account;
use super::policy::{AllowAllPolicy, LedgerPolicy};
use super::result::{
    CommittedBatch, CreateAccountResult, CreateTransferResult, RefundDelta, TombstoneRecord,
    TrialBalance,
};
use super::transfer::{Transfer, TransferFlags};

pub use state::{PendingState, StoredTransfer};

use apply::{apply_direct_or_pending, apply_post_pending, apply_void_pending};
use reversal::{apply_refund, apply_void_or_tombstone};
use state::{merge_delta, ChainOverlay};
use validate::{split_linked_chains, validate_account_create, validate_transfer_static};

/// 核心账本状态机配置。
#[derive(Copy, Clone, Debug, Eq, PartialEq)]
#[non_exhaustive]
pub struct LedgerConfig {
    /// 单条 `LINKED` 原子链允许的最大笔数，默认 64。
    pub max_linked_chain: usize,
    /// 是否由外部冷存储兜底；为 true 时热窗口未命中的引用单返回 `NeedColdLoad`。
    pub cold_store_backed: bool,
}

impl Default for LedgerConfig {
    fn default() -> Self {
        Self {
            max_linked_chain: 64,
            cold_store_backed: false,
        }
    }
}

/// 纯同步、无外部 I/O 的复式账本核心状态机。
pub struct LedgerEngine {
    config: LedgerConfig,
    accounts: HashMap<u128, Account>,
    transfers: HashMap<u128, StoredTransfer>,
    tombstones: HashMap<u128, TombstoneRecord>,
    refunded_totals: HashMap<u128, u128>,
    cold_absent_transfers: HashSet<u128>,
    policy: Box<dyn LedgerPolicy>,
}

impl Default for LedgerEngine {
    fn default() -> Self {
        Self::new()
    }
}

impl LedgerEngine {
    pub fn new() -> Self {
        Self::with_config(LedgerConfig::default())
    }

    pub fn with_config(config: LedgerConfig) -> Self {
        Self {
            config,
            accounts: HashMap::new(),
            transfers: HashMap::new(),
            tombstones: HashMap::new(),
            refunded_totals: HashMap::new(),
            cold_absent_transfers: HashSet::new(),
            policy: Box::new(AllowAllPolicy),
        }
    }

    pub fn with_policy(mut self, policy: impl LedgerPolicy + 'static) -> Self {
        self.policy = Box::new(policy);
        self
    }

    pub fn config(&self) -> LedgerConfig {
        self.config
    }

    pub fn account(&self, id: u128) -> Option<&Account> {
        self.accounts.get(&id)
    }

    pub fn transfer(&self, id: u128) -> Option<&StoredTransfer> {
        self.transfers.get(&id)
    }

    pub fn refunded_amount(&self, original_transfer_id: u128) -> u128 {
        self.refunded_totals
            .get(&original_transfer_id)
            .copied()
            .unwrap_or(0)
    }

    pub fn has_tombstone(&self, target_transfer_id: u128) -> bool {
        self.tombstones.contains_key(&target_transfer_id)
    }

    /// 供运行时层 Single-Flight 冷加载后注入冷账户。
    pub fn inject_cold_account(&mut self, account: Account) {
        self.accounts.insert(account.id, account);
    }

    /// 供运行时层 Single-Flight 冷加载后注入冷单及其累计已退金额。
    pub fn inject_cold_transfer(&mut self, stored: StoredTransfer, refunded_total: u128) {
        let id = stored.transfer.id;
        self.cold_absent_transfers.remove(&id);
        self.transfers.insert(id, stored);
        if refunded_total > 0 {
            self.refunded_totals.insert(id, refunded_total);
        } else {
            self.refunded_totals.remove(&id);
        }
    }

    /// 告知状态机某原单经冷存储确认不存在，允许 `VOID_OR_TOMBSTONE` 安全写入墓碑。
    pub fn mark_cold_transfer_absent(&mut self, transfer_id: u128) {
        if !self.transfers.contains_key(&transfer_id) {
            self.cold_absent_transfers.insert(transfer_id);
        }
    }

    /// 将单据从内存热窗口淘汰（不删除持久化记录），用于限制热窗口内存占用。
    pub fn evict_transfer_from_hot_window(&mut self, transfer_id: u128) -> Option<StoredTransfer> {
        self.refunded_totals.remove(&transfer_id);
        self.cold_absent_transfers.remove(&transfer_id);
        self.transfers.remove(&transfer_id)
    }

    /// 批量创建账户，逐条独立成败，返回结果列表与待落盘快照。
    pub fn create_accounts(
        &mut self,
        batch: &[Account],
        now_ms: u64,
    ) -> (Vec<CreateAccountResult>, CommittedBatch) {
        let mut results = Vec::with_capacity(batch.len());
        let mut committed = CommittedBatch {
            timestamp_ms: now_ms,
            ..CommittedBatch::default()
        };

        for input in batch {
            if let Err(err) = validate_account_create(input) {
                results.push(err);
                continue;
            }
            if let Some(existing) = self.accounts.get(&input.id) {
                if existing.matches_creation_payload(input) {
                    results.push(CreateAccountResult::Exists);
                } else {
                    results.push(CreateAccountResult::ExistsWithDifferentPayload);
                }
                continue;
            }
            let mut created = *input;
            created.timestamp = now_ms;
            self.accounts.insert(created.id, created);
            committed.accounts.push(created);
            results.push(CreateAccountResult::Ok);
        }

        (results, committed)
    }

    /// 批量执行转账：独立单据互不影响，`LINKED` 链局部原子全成或全败。
    pub fn create_transfers(
        &mut self,
        batch: &[Transfer],
        now_ms: u64,
    ) -> (Vec<CreateTransferResult>, CommittedBatch) {
        let mut results = vec![CreateTransferResult::LinkedEventFailed; batch.len()];
        let mut committed = CommittedBatch {
            timestamp_ms: now_ms,
            ..CommittedBatch::default()
        };
        let mut touched_accounts = BTreeMap::new();
        let mut batch_refunds = BTreeMap::new();

        for (start, end) in split_linked_chains(batch) {
            let slice = &batch[start..end];
            let chain_len = slice.len();
            if slice[chain_len - 1].flags.contains(TransferFlags::LINKED) {
                results[start..end].fill(CreateTransferResult::LinkedChainOpen);
                continue;
            }
            if chain_len > self.config.max_linked_chain {
                results[start..end].fill(CreateTransferResult::LinkedChainTooLong);
                continue;
            }
            self.execute_chain(
                slice,
                now_ms,
                &mut results[start..end],
                &mut touched_accounts,
                &mut batch_refunds,
                &mut committed,
            );
        }

        committed.accounts = touched_accounts.into_values().collect();
        committed.refund_deltas = batch_refunds
            .into_iter()
            .map(|(original_transfer_id, refunded_total)| RefundDelta {
                original_transfer_id,
                refunded_total,
            })
            .collect();
        (results, committed)
    }

    /// 校验单个资产域的复式试算平衡：`SUM(debits) == SUM(credits)`（已入账与在途分别守恒）。
    pub fn trial_balance(&self, ledger: u32) -> TrialBalance {
        let mut debits_posted = 0u128;
        let mut credits_posted = 0u128;
        let mut debits_pending = 0u128;
        let mut credits_pending = 0u128;
        let mut overflowed = false;
        let mut add = |acc: &mut u128, v: u128| match acc.checked_add(v) {
            Some(next) => *acc = next,
            None => overflowed = true,
        };

        for account in self.accounts.values().filter(|acc| acc.ledger == ledger) {
            add(&mut debits_posted, account.debits_posted);
            add(&mut credits_posted, account.credits_posted);
            add(&mut debits_pending, account.debits_pending);
            add(&mut credits_pending, account.credits_pending);
        }

        TrialBalance {
            ledger,
            debits_posted,
            credits_posted,
            debits_pending,
            credits_pending,
            balanced: !overflowed
                && debits_posted == credits_posted
                && debits_pending == credits_pending,
        }
    }

    fn execute_chain(
        &mut self,
        slice: &[Transfer],
        now_ms: u64,
        out: &mut [CreateTransferResult],
        touched_accounts: &mut BTreeMap<u128, Account>,
        batch_refunds: &mut BTreeMap<u128, u128>,
        committed: &mut CommittedBatch,
    ) {
        let mut overlay = ChainOverlay::new(
            &self.accounts,
            &self.transfers,
            &self.tombstones,
            &self.refunded_totals,
            &self.cold_absent_transfers,
        );
        let mut chain_results = Vec::with_capacity(slice.len());
        let mut failed_at: Option<(usize, CreateTransferResult)> = None;

        for (idx, transfer) in slice.iter().enumerate() {
            let res = self.eval_single(&mut overlay, *transfer, now_ms);
            if res.is_committed() || res.is_idempotent_hit() {
                chain_results.push(res);
            } else {
                failed_at = Some((idx, res));
                break;
            }
        }

        if let Some((idx, err)) = failed_at {
            out.fill(CreateTransferResult::LinkedEventFailed);
            out[idx] = err;
            return;
        }

        let delta = overlay.into_delta();
        merge_delta(
            delta,
            &mut self.accounts,
            &mut self.transfers,
            &mut self.tombstones,
            &mut self.refunded_totals,
            &mut self.cold_absent_transfers,
            touched_accounts,
            batch_refunds,
            committed,
        );
        out.copy_from_slice(&chain_results);
    }

    fn eval_single(
        &self,
        overlay: &mut ChainOverlay<'_>,
        transfer: Transfer,
        now_ms: u64,
    ) -> CreateTransferResult {
        if let Err(err) = validate_transfer_static(&transfer) {
            return err;
        }
        if let Some(existing) = overlay.get_transfer(transfer.id) {
            if existing.matches_request(&transfer) {
                return CreateTransferResult::Exists;
            }
            return CreateTransferResult::ExistsWithDifferentPayload;
        }
        // 正向单若命中防悬挂墓碑必须被拦截，防止冲正之后迟到的扣款生效。
        if !transfer.flags.contains(TransferFlags::VOID_OR_TOMBSTONE)
            && overlay.has_tombstone(transfer.id)
        {
            return CreateTransferResult::BlockedByTombstone;
        }

        let cold = self.config.cold_store_backed;
        if transfer.flags.contains(TransferFlags::POST_PENDING) {
            apply_post_pending(overlay, transfer, now_ms, cold, self.policy.as_ref())
        } else if transfer.flags.contains(TransferFlags::VOID_PENDING) {
            apply_void_pending(overlay, transfer, now_ms, cold, self.policy.as_ref())
        } else if transfer.flags.contains(TransferFlags::REFUND) {
            apply_refund(overlay, transfer, now_ms, cold, self.policy.as_ref())
        } else if transfer.flags.contains(TransferFlags::VOID_OR_TOMBSTONE) {
            apply_void_or_tombstone(overlay, transfer, now_ms, cold, self.policy.as_ref())
        } else {
            apply_direct_or_pending(overlay, transfer, now_ms, self.policy.as_ref())
        }
    }
}
