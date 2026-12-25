//! 状态机崩溃恢复重放、墓碑注入、热窗口淘汰与检查点导出辅助方法。

use super::super::account::Account;
use super::super::result::{CommittedBatch, CommittedTransfer, RefundDelta, TombstoneRecord};
use super::super::transfer::TransferStatus;
use super::LedgerEngine;
use super::state::{PendingState, StoredTransfer};

impl LedgerEngine {
    /// 供运行时层冷加载或重放时注入防悬挂墓碑记录。
    pub fn inject_tombstone(&mut self, record: TombstoneRecord) {
        self.tombstones
            .entry(record.target_transfer_id)
            .or_insert(record);
    }

    /// 按持久化已落盘的提交批次直接重放内存投影，用于分片重启恢复。
    pub fn replay_committed_batch(&mut self, batch: &CommittedBatch) {
        for account in &batch.accounts {
            self.accounts.insert(account.id, *account);
        }
        for item in &batch.transfers {
            let stored = stored_from_committed(item);
            self.cold_absent_transfers.remove(&item.transfer.id);
            self.transfers.insert(item.transfer.id, stored);
            if item.status == TransferStatus::VoidedOriginal
                && item.transfer.pending_id != 0
                && let Some(target) = self.transfers.get_mut(&item.transfer.pending_id)
            {
                target.voided = true;
            }
        }
        for tomb in &batch.tombstones {
            self.tombstones
                .entry(tomb.target_transfer_id)
                .or_insert(*tomb);
        }
        for delta in &batch.refund_deltas {
            let entry = self
                .refunded_totals
                .entry(delta.original_transfer_id)
                .or_insert(0);
            if delta.refunded_total > *entry {
                *entry = delta.refunded_total;
            }
        }
        for resolved in &batch.resolved_pendings {
            if let Some(target) = self.transfers.get_mut(&resolved.pending_transfer_id) {
                target.pending_state = if resolved.posted {
                    PendingState::Posted
                } else {
                    PendingState::Voided
                };
            }
        }
    }

    /// 导出当前内存状态快照要素，供持久化层生成检查点。
    pub fn snapshot_parts(
        &self,
    ) -> (
        Vec<Account>,
        Vec<StoredTransfer>,
        Vec<TombstoneRecord>,
        Vec<RefundDelta>,
    ) {
        let accounts = self.accounts.values().copied().collect();
        let transfers = self.transfers.values().copied().collect();
        let tombstones = self.tombstones.values().copied().collect();
        let refunds = self
            .refunded_totals
            .iter()
            .map(|(&original_transfer_id, &refunded_total)| RefundDelta {
                original_transfer_id,
                refunded_total,
            })
            .collect();
        (accounts, transfers, tombstones, refunds)
    }

    /// 返回当前热窗口中缓存的单据数量。
    pub fn hot_transfer_count(&self) -> usize {
        self.transfers.len()
    }

    /// 当热窗口超出上限时淘汰最旧的非在途单据，保留 `PendingState::Open` 避免误淘汰未核销冻结单。
    pub fn trim_hot_window(&mut self, max_transfers: usize) -> usize {
        if self.transfers.len() <= max_transfers {
            return 0;
        }
        let excess = self.transfers.len() - max_transfers;
        let mut candidates: Vec<(u64, u128)> = self
            .transfers
            .values()
            .filter(|tx| !matches!(tx.pending_state, PendingState::Open { .. }))
            .map(|tx| (tx.transfer.timestamp, tx.transfer.id))
            .collect();
        candidates.sort_unstable();
        let mut evicted = 0;
        for (_, id) in candidates.into_iter().take(excess) {
            if self.evict_transfer_from_hot_window(id).is_some() {
                evicted += 1;
            }
        }
        evicted
    }
}

fn stored_from_committed(item: &CommittedTransfer) -> StoredTransfer {
    let pending_state = match item.status {
        TransferStatus::Pending { expires_at_ms } => PendingState::Open { expires_at_ms },
        _ => PendingState::NotPending,
    };
    StoredTransfer {
        transfer: item.transfer,
        effective_amount: item.effective_amount,
        status: item.status,
        pending_state,
        voided: false,
    }
}
