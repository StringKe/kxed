//! 内存与本地 WAL 共用的分片状态投影归约器，确保两类后端语义完全一致。

use std::collections::HashMap;

use crate::core::{
    Account, CommittedBatch, CommittedTransfer, PendingState, StoredTransfer, TombstoneRecord,
    TransferStatus,
};

use super::error::StoreError;
use super::types::{ColdTransferLookup, GroupSnapshot, GroupState, LedgerCommitEvent};

/// 单个分片在内存中的权威状态投影。
#[derive(Clone, Debug, Default)]
pub(super) struct GroupProjection {
    pub(super) claimed: bool,
    pub(super) fence: u64,
    pub(super) commit_seq: u64,
    pub(super) snapshot: Option<GroupSnapshot>,
    pub(super) accounts: HashMap<u128, Account>,
    pub(super) transfers: HashMap<u128, StoredTransfer>,
    pub(super) tombstones: HashMap<u128, TombstoneRecord>,
    pub(super) refunded_totals: HashMap<u128, u128>,
    pub(super) events: Vec<LedgerCommitEvent>,
}

impl GroupProjection {
    pub(super) fn claim(&mut self, group_id: &str, fence: u64) -> Result<GroupState, StoreError> {
        if self.claimed && fence < self.fence {
            return Err(StoreError::FenceStale {
                expected: self.fence,
                actual: fence,
            });
        }
        self.claimed = true;
        self.fence = fence;
        Ok(self.group_state(group_id))
    }

    pub(super) fn check_active_fence(&self, fence: u64) -> Result<(), StoreError> {
        if !self.claimed {
            return Err(StoreError::FenceStale {
                expected: self.fence.max(1),
                actual: fence,
            });
        }
        if fence != self.fence {
            return Err(StoreError::FenceStale {
                expected: self.fence,
                actual: fence,
            });
        }
        Ok(())
    }

    pub(super) fn check_snapshot_seq(&self, snapshot_seq: u64) -> Result<(), StoreError> {
        let current_snapshot_seq = self.snapshot.as_ref().map_or(0, |snap| snap.commit_seq);
        if snapshot_seq < current_snapshot_seq {
            return Err(StoreError::Conflict(format!(
                "snapshot commit_seq {snapshot_seq} regresses below current {current_snapshot_seq}"
            )));
        }
        if snapshot_seq > self.commit_seq {
            return Err(StoreError::Conflict(format!(
                "snapshot commit_seq {snapshot_seq} exceeds group commit_seq {}",
                self.commit_seq
            )));
        }
        Ok(())
    }

    pub(super) fn apply_batch(
        &mut self,
        group_id: &str,
        fence: u64,
        commit_seq: u64,
        batch: &CommittedBatch,
    ) -> (LedgerCommitEvent, Vec<u128>) {
        self.claimed = true;
        if fence > self.fence {
            self.fence = fence;
        }
        if commit_seq > self.commit_seq {
            self.commit_seq = commit_seq;
        }

        for account in &batch.accounts {
            self.accounts.insert(account.id, *account);
        }

        let mut committed_transfer_ids = Vec::with_capacity(batch.transfers.len());
        for item in &batch.transfers {
            if self.transfers.contains_key(&item.transfer.id) {
                continue;
            }
            let stored = stored_from_committed(item);
            self.transfers.insert(item.transfer.id, stored);
            committed_transfer_ids.push(item.transfer.id);

            if item.status == TransferStatus::VoidedOriginal && item.transfer.pending_id != 0 {
                if let Some(target) = self.transfers.get_mut(&item.transfer.pending_id) {
                    target.voided = true;
                }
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

        let event = LedgerCommitEvent {
            group_id: group_id.to_owned(),
            commit_seq,
            fence,
            timestamp_ms: batch.timestamp_ms,
            batch: batch.clone(),
        };
        self.events.push(event.clone());
        (event, committed_transfer_ids)
    }

    pub(super) fn apply_snapshot(&mut self, snapshot: GroupSnapshot) {
        self.commit_seq = self.commit_seq.max(snapshot.commit_seq);
        for acc in &snapshot.accounts {
            self.accounts.insert(acc.id, *acc);
        }
        for tx in &snapshot.transfers {
            self.transfers.insert(tx.transfer.id, *tx);
        }
        for tomb in &snapshot.tombstones {
            self.tombstones.insert(tomb.target_transfer_id, *tomb);
        }
        for refund in &snapshot.refunded_totals {
            let entry = self
                .refunded_totals
                .entry(refund.original_transfer_id)
                .or_insert(0);
            if refund.refunded_total > *entry {
                *entry = refund.refunded_total;
            }
        }
        let cutoff = snapshot.commit_seq;
        self.events.retain(|ev| ev.commit_seq > cutoff);
        self.snapshot = Some(snapshot);
    }

    pub(super) fn lookup_transfer(&self, transfer_id: u128) -> ColdTransferLookup {
        let transfer = self.transfers.get(&transfer_id).copied();
        let pending_state = transfer.map(|tx| tx.pending_state);
        let refunded_amount = self
            .refunded_totals
            .get(&transfer_id)
            .copied()
            .unwrap_or(0);
        let tombstone = self.tombstones.get(&transfer_id).copied();
        ColdTransferLookup {
            transfer,
            refunded_amount,
            pending_state,
            tombstone,
        }
    }

    pub(super) fn events_since(&self, after_seq: u64, limit: usize) -> Vec<LedgerCommitEvent> {
        if limit == 0 {
            return Vec::new();
        }
        self.events
            .iter()
            .filter(|ev| ev.commit_seq > after_seq)
            .take(limit)
            .cloned()
            .collect()
    }

    pub(super) fn group_state(&self, group_id: &str) -> GroupState {
        let snapshot_seq = self.snapshot.as_ref().map_or(0, |snap| snap.commit_seq);
        let tail_events = self
            .events
            .iter()
            .filter(|ev| ev.commit_seq > snapshot_seq)
            .cloned()
            .collect();
        GroupState {
            group_id: group_id.to_owned(),
            fence: self.fence,
            commit_seq: self.commit_seq,
            snapshot: self.snapshot.clone(),
            tail_events,
        }
    }
}

/// 将单条生效流水映射为带 `PendingState` 语义的存储记录。
pub(super) fn stored_from_committed(item: &CommittedTransfer) -> StoredTransfer {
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
