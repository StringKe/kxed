//! 账本状态机输出类型：执行结果码、试算平衡报告与持久化提交批次。

use serde::{Deserialize, Serialize};

use super::account::Account;
use super::transfer::{Transfer, TransferStatus};

/// 创建账户单条执行结果。
#[derive(Copy, Clone, Debug, Eq, PartialEq, Serialize, Deserialize)]
pub enum CreateAccountResult {
    Ok,
    Exists,
    ExistsWithDifferentPayload,
    InvalidId,
    InvalidLedger,
    InvalidCode,
    InvalidFlags,
    MutuallyExclusiveFlags,
    NonZeroInitialBalance,
    ClosedOnCreate,
}

/// 创建转账单条执行结果。
#[derive(Copy, Clone, Debug, Eq, PartialEq, Serialize, Deserialize)]
pub enum CreateTransferResult {
    Ok { effective_amount: u128 },
    Exists,
    ExistsWithDifferentPayload,
    VoidedNoop,
    BlockedByTombstone,
    NeedColdLoad(u128),
    InvalidId,
    SameAccount,
    ZeroAmount,
    InvalidLedger,
    InvalidCode,
    InvalidFlags,
    MutuallyExclusiveFlags,
    LinkedEventFailed,
    LinkedChainTooLong,
    LinkedChainOpen,
    DebitAccountNotFound,
    CreditAccountNotFound,
    LedgerMismatch,
    AccountClosed,
    AccountRestricted,
    AccountHasPendingTransfers,
    ExceedsCredits,
    ExceedsDebits,
    Overflow,
    PendingIdRequired,
    PendingIdMustBeZero,
    TimeoutRequiresPending,
    PendingTransferNotFound,
    PendingTransferExpired,
    PendingTransferAlreadyResolved,
    PendingTransferMismatch,
    ExceedsPendingAmount,
    RefundTargetNotPosted,
    RefundDirectionMismatch,
    ExceedsRefundableAmount,
    VoidTargetNotVoidable,
    VoidTargetAlreadyVoided,
    VoidTargetHasRefunds,
    PolicyDenied(u16),
}

impl CreateTransferResult {
    pub const fn is_committed(&self) -> bool {
        matches!(self, Self::Ok { .. } | Self::VoidedNoop)
    }

    pub const fn is_idempotent_hit(&self) -> bool {
        matches!(self, Self::Exists)
    }
}

/// 单个币种/资产域的试算平衡核验结果。
#[derive(Copy, Clone, Debug, Eq, PartialEq, Serialize, Deserialize)]
pub struct TrialBalance {
    pub ledger: u32,
    pub debits_posted: u128,
    pub credits_posted: u128,
    pub debits_pending: u128,
    pub credits_pending: u128,
    pub balanced: bool,
}

/// 单笔生效并待落盘的流水快照。
#[derive(Copy, Clone, Debug, Eq, PartialEq, Serialize, Deserialize)]
pub struct CommittedTransfer {
    pub transfer: Transfer,
    pub effective_amount: u128,
    pub status: TransferStatus,
}

/// 防悬挂墓碑记录，用于拦截冲正之后才到达的迟到正向单。
#[derive(Copy, Clone, Debug, Eq, PartialEq, Serialize, Deserialize)]
pub struct TombstoneRecord {
    pub target_transfer_id: u128,
    pub void_transfer_id: u128,
    pub timestamp_ms: u64,
}

/// 退款累计追踪增量，供持久化层更新原单已退总额。
#[derive(Copy, Clone, Debug, Eq, PartialEq, Serialize, Deserialize)]
pub struct RefundDelta {
    pub original_transfer_id: u128,
    pub refunded_total: u128,
}

/// 预留单核销/取消状态迁移增量。
#[derive(Copy, Clone, Debug, Eq, PartialEq, Serialize, Deserialize)]
pub struct ResolvedPending {
    pub pending_transfer_id: u128,
    pub resolver_transfer_id: u128,
    pub posted: bool,
    pub effective_amount: u128,
}

/// 单批状态机提交产出的完整增量，供持久化层原子落盘。
#[derive(Clone, Debug, Default, Eq, PartialEq, Serialize, Deserialize)]
pub struct CommittedBatch {
    pub timestamp_ms: u64,
    pub accounts: Vec<Account>,
    pub transfers: Vec<CommittedTransfer>,
    pub tombstones: Vec<TombstoneRecord>,
    pub refund_deltas: Vec<RefundDelta>,
    pub resolved_pendings: Vec<ResolvedPending>,
}

impl CommittedBatch {
    pub fn is_empty(&self) -> bool {
        self.accounts.is_empty()
            && self.transfers.is_empty()
            && self.tombstones.is_empty()
            && self.refund_deltas.is_empty()
            && self.resolved_pendings.is_empty()
    }
}
