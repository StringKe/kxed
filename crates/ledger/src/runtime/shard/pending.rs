//! 分片内待确认批次追踪器：维护已提交与待确认边界，并为重复写入提供共享回执等待。

use std::collections::{HashMap, VecDeque};

use crate::core::{Account, CommittedBatch, LedgerEngine, Transfer};

use super::super::committer::CommitOutcomeRx;

struct PendingBatch {
    batch_id: u64,
    batch: CommittedBatch,
}

/// 追踪分片内已提交给 `GroupCommitter` 但尚未收到持久化回执的批次及涉及的账户与单据。
#[derive(Default)]
pub(super) struct PendingLedgerTracker {
    next_batch_id: u64,
    batches: VecDeque<PendingBatch>,
    accounts: HashMap<u128, (u64, CommitOutcomeRx)>,
    transfers: HashMap<u128, (u64, CommitOutcomeRx)>,
}

impl PendingLedgerTracker {
    pub(super) fn new() -> Self {
        Self::default()
    }

    pub(super) fn allocate_batch_id(&mut self) -> u64 {
        self.next_batch_id = self.next_batch_id.saturating_add(1);
        self.next_batch_id
    }

    /// 登记已投递到提交器的待确认批次，供后续重叠或重复请求共享等待该批回执。
    pub(super) fn record_submitted(
        &mut self,
        batch_id: u64,
        batch: CommittedBatch,
        wait_rx: CommitOutcomeRx,
    ) {
        for acc in &batch.accounts {
            self.accounts.insert(acc.id, (batch_id, wait_rx.clone()));
        }
        for tx in &batch.transfers {
            self.transfers
                .insert(tx.transfer.id, (batch_id, wait_rx.clone()));
        }
        for tomb in &batch.tombstones {
            self.transfers
                .insert(tomb.target_transfer_id, (batch_id, wait_rx.clone()));
        }
        for delta in &batch.refund_deltas {
            self.transfers
                .insert(delta.original_transfer_id, (batch_id, wait_rx.clone()));
        }
        for resolved in &batch.resolved_pendings {
            self.transfers
                .insert(resolved.pending_transfer_id, (batch_id, wait_rx.clone()));
        }
        self.batches.push_back(PendingBatch { batch_id, batch });
    }

    /// 若账户创建请求涉及仍在提交中的账户，返回最晚依赖批次的共享回执接收端。
    pub(super) fn wait_for_accounts(&self, accounts: &[Account]) -> Option<CommitOutcomeRx> {
        let mut latest: Option<(u64, &CommitOutcomeRx)> = None;
        for acc in accounts {
            if let Some((bid, rx)) = self.accounts.get(&acc.id) {
                update_latest(&mut latest, *bid, rx);
            }
        }
        latest.map(|(_, rx)| rx.clone())
    }

    /// 若转账请求涉及仍在提交中的单据或账户，返回最晚依赖批次的共享回执接收端。
    pub(super) fn wait_for_transfers(&self, transfers: &[Transfer]) -> Option<CommitOutcomeRx> {
        let mut latest: Option<(u64, &CommitOutcomeRx)> = None;
        for tx in transfers {
            if let Some((bid, rx)) = self.transfers.get(&tx.id) {
                update_latest(&mut latest, *bid, rx);
            }
            if tx.pending_id != 0
                && let Some((bid, rx)) = self.transfers.get(&tx.pending_id)
            {
                update_latest(&mut latest, *bid, rx);
            }
            if tx.debit_account_id != 0
                && let Some((bid, rx)) = self.accounts.get(&tx.debit_account_id)
            {
                update_latest(&mut latest, *bid, rx);
            }
            if tx.credit_account_id != 0
                && let Some((bid, rx)) = self.accounts.get(&tx.credit_account_id)
            {
                update_latest(&mut latest, *bid, rx);
            }
        }
        latest.map(|(_, rx)| rx.clone())
    }

    /// 收到持久化成功回执后，按批次顺序推进已确认状态机并清理不再在途的依赖索引。
    pub(super) fn ack_committed(
        &mut self,
        acked_batch_id: u64,
        committed_engine: &mut LedgerEngine,
        hot_window_limit: usize,
    ) {
        let mut applied_any = false;
        while self
            .batches
            .front()
            .is_some_and(|pending| pending.batch_id <= acked_batch_id)
        {
            let Some(pending) = self.batches.pop_front() else {
                break;
            };
            let bid = pending.batch_id;
            committed_engine.replay_committed_batch(&pending.batch);
            applied_any = true;
            for acc in &pending.batch.accounts {
                remove_if_obsolete(&mut self.accounts, acc.id, bid);
            }
            for tx in &pending.batch.transfers {
                remove_if_obsolete(&mut self.transfers, tx.transfer.id, bid);
            }
            for tomb in &pending.batch.tombstones {
                remove_if_obsolete(&mut self.transfers, tomb.target_transfer_id, bid);
            }
            for delta in &pending.batch.refund_deltas {
                remove_if_obsolete(&mut self.transfers, delta.original_transfer_id, bid);
            }
            for resolved in &pending.batch.resolved_pendings {
                remove_if_obsolete(&mut self.transfers, resolved.pending_transfer_id, bid);
            }
        }
        if applied_any && hot_window_limit > 0 {
            committed_engine.trim_hot_window(hot_window_limit);
        }
    }

    pub(super) fn clear(&mut self) {
        self.batches.clear();
        self.accounts.clear();
        self.transfers.clear();
    }
}

fn update_latest<'a>(
    latest: &mut Option<(u64, &'a CommitOutcomeRx)>,
    batch_id: u64,
    rx: &'a CommitOutcomeRx,
) {
    if latest.is_none_or(|(cur, _)| batch_id > cur) {
        *latest = Some((batch_id, rx));
    }
}

fn remove_if_obsolete(
    map: &mut HashMap<u128, (u64, CommitOutcomeRx)>,
    key: u128,
    acked_batch_id: u64,
) {
    if map.get(&key).is_some_and(|(bid, _)| *bid <= acked_batch_id) {
        map.remove(&key);
    }
}
