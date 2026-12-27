//! 纯内存线程安全账本存储实现，供单测与本地开发期使用。

use std::collections::HashMap;

use parking_lot::RwLock;

use crate::core::{Account, CommittedBatch};

use super::error::StoreError;
use super::state::GroupProjection;
use super::types::{
    ColdTransferLookup, CommitReceipt, GroupSnapshot, GroupState, LedgerCommitEvent,
};
use super::{LedgerStore, StoreFuture};

/// 基于 `parking_lot::RwLock` 的纯内存 [`LedgerStore`] 实现。
#[derive(Debug, Default)]
pub struct MemoryLedgerStore {
    groups: RwLock<HashMap<String, GroupProjection>>,
}

impl MemoryLedgerStore {
    pub fn new() -> Self {
        Self::default()
    }
}

impl LedgerStore for MemoryLedgerStore {
    fn is_process_local(&self) -> bool {
        true
    }

    fn claim_group<'a>(
        &'a self,
        group_id: &'a str,
        fence: u64,
    ) -> StoreFuture<'a, Result<GroupState, StoreError>> {
        Box::pin(async move {
            let mut groups = self.groups.write();
            let group = groups.entry(group_id.to_owned()).or_default();
            group.claim(group_id, fence)
        })
    }

    fn commit_batch<'a>(
        &'a self,
        group_id: &'a str,
        fence: u64,
        batch: &'a CommittedBatch,
    ) -> StoreFuture<'a, Result<CommitReceipt, StoreError>> {
        Box::pin(async move {
            let mut groups = self.groups.write();
            let group = groups.entry(group_id.to_owned()).or_default();
            group.check_active_fence(fence)?;
            let next_seq = group
                .commit_seq
                .checked_add(1)
                .ok_or_else(|| StoreError::Conflict("commit_seq overflow".to_owned()))?;
            let (_, committed_transfer_ids) = group.apply_batch(group_id, fence, next_seq, batch);
            Ok(CommitReceipt {
                commit_seq: next_seq,
                committed_transfer_ids,
            })
        })
    }

    fn load_account<'a>(
        &'a self,
        group_id: &'a str,
        account_id: u128,
    ) -> StoreFuture<'a, Result<Option<Account>, StoreError>> {
        Box::pin(async move {
            let groups = self.groups.read();
            Ok(groups
                .get(group_id)
                .and_then(|group| group.accounts.get(&account_id).copied()))
        })
    }

    fn load_transfer<'a>(
        &'a self,
        group_id: &'a str,
        transfer_id: u128,
    ) -> StoreFuture<'a, Result<ColdTransferLookup, StoreError>> {
        Box::pin(async move {
            let groups = self.groups.read();
            Ok(groups
                .get(group_id)
                .map(|group| group.lookup_transfer(transfer_id))
                .unwrap_or_default())
        })
    }

    fn load_events_since<'a>(
        &'a self,
        group_id: &'a str,
        after_seq: u64,
        limit: usize,
    ) -> StoreFuture<'a, Result<Vec<LedgerCommitEvent>, StoreError>> {
        Box::pin(async move {
            let groups = self.groups.read();
            Ok(groups
                .get(group_id)
                .map(|group| group.events_since(after_seq, limit))
                .unwrap_or_default())
        })
    }

    fn save_snapshot<'a>(
        &'a self,
        group_id: &'a str,
        fence: u64,
        snapshot: &'a GroupSnapshot,
    ) -> StoreFuture<'a, Result<(), StoreError>> {
        Box::pin(async move {
            let mut groups = self.groups.write();
            let group = groups.entry(group_id.to_owned()).or_default();
            group.check_active_fence(fence)?;
            group.check_snapshot_seq(snapshot.commit_seq)?;
            group.apply_snapshot(snapshot.clone());
            Ok(())
        })
    }
}
