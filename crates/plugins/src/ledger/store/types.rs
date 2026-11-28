//! 持久化存储层核心数据契约。

use serde::{Deserialize, Serialize};

use crate::ledger::core::{
    Account, CommittedBatch, PendingState, RefundDelta, StoredTransfer, TombstoneRecord,
};

/// 认领分片后返回的最新状态，含检查点快照与快照之后待重放的尾部提交事件。
#[derive(Clone, Debug, Default, Eq, PartialEq, Serialize, Deserialize)]
pub struct GroupState {
    pub group_id: String,
    pub fence: u64,
    pub commit_seq: u64,
    pub snapshot: Option<GroupSnapshot>,
    pub tail_events: Vec<LedgerCommitEvent>,
}

/// 单批落盘成功回执：返回单调提交序号与本次真正新写入的流水 ID 列表。
#[derive(Clone, Debug, Default, Eq, PartialEq, Serialize, Deserialize)]
pub struct CommitReceipt {
    pub commit_seq: u64,
    pub committed_transfer_ids: Vec<u128>,
}

/// 冷单回查结果：同时携带原单、累计已退金额、预留状态与墓碑信息。
#[derive(Clone, Debug, Default, Eq, PartialEq, Serialize, Deserialize)]
pub struct ColdTransferLookup {
    pub transfer: Option<StoredTransfer>,
    pub refunded_amount: u128,
    pub pending_state: Option<PendingState>,
    pub tombstone: Option<TombstoneRecord>,
}

impl ColdTransferLookup {
    pub const fn has_tombstone(&self) -> bool {
        self.tombstone.is_some()
    }
}

/// 单调递增的账本提交事件，用于崩溃恢复、Outbox 下游消费与切日对账。
#[derive(Clone, Debug, Default, Eq, PartialEq, Serialize, Deserialize)]
pub struct LedgerCommitEvent {
    pub group_id: String,
    pub commit_seq: u64,
    pub fence: u64,
    pub timestamp_ms: u64,
    pub batch: CommittedBatch,
}

/// 分片检查点快照，用于在重启时跳过历史事件并安全截断 WAL。
#[derive(Clone, Debug, Default, Eq, PartialEq, Serialize, Deserialize)]
pub struct GroupSnapshot {
    pub group_id: String,
    pub commit_seq: u64,
    pub timestamp_ms: u64,
    pub accounts: Vec<Account>,
    pub transfers: Vec<StoredTransfer>,
    pub tombstones: Vec<TombstoneRecord>,
    pub refunded_totals: Vec<RefundDelta>,
}
