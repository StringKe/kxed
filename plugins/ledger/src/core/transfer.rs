//! 复式账本转账模型、标志位与单据生命周期状态。

use std::ops::{BitAnd, BitOr, BitOrAssign};

use serde::{Deserialize, Serialize};

/// 转账语义标志位，组合表达两阶段预留、原子链、自动截断、退款与冲正。
#[derive(Copy, Clone, Debug, Default, Eq, PartialEq, Hash, Serialize, Deserialize)]
#[repr(transparent)]
pub struct TransferFlags(u32);

impl TransferFlags {
    pub const NONE: Self = Self(0);
    pub const LINKED: Self = Self(1 << 0);
    pub const PENDING: Self = Self(1 << 1);
    pub const POST_PENDING: Self = Self(1 << 2);
    pub const VOID_PENDING: Self = Self(1 << 3);
    pub const BALANCING_DEBIT: Self = Self(1 << 4);
    pub const BALANCING_CREDIT: Self = Self(1 << 5);
    pub const REFUND: Self = Self(1 << 6);
    pub const VOID_OR_TOMBSTONE: Self = Self(1 << 7);
    pub const CLOSING_DEBIT: Self = Self(1 << 8);
    pub const CLOSING_CREDIT: Self = Self(1 << 9);

    const KNOWN_MASK: u32 = Self::LINKED.0
        | Self::PENDING.0
        | Self::POST_PENDING.0
        | Self::VOID_PENDING.0
        | Self::BALANCING_DEBIT.0
        | Self::BALANCING_CREDIT.0
        | Self::REFUND.0
        | Self::VOID_OR_TOMBSTONE.0
        | Self::CLOSING_DEBIT.0
        | Self::CLOSING_CREDIT.0;

    pub const fn from_bits(bits: u32) -> Option<Self> {
        if bits & !Self::KNOWN_MASK == 0 {
            Some(Self(bits))
        } else {
            None
        }
    }

    pub const fn from_bits_truncate(bits: u32) -> Self {
        Self(bits & Self::KNOWN_MASK)
    }

    pub const fn bits(self) -> u32 {
        self.0
    }

    pub const fn is_empty(self) -> bool {
        self.0 == 0
    }

    pub const fn has_unknown_bits(self) -> bool {
        self.0 & !Self::KNOWN_MASK != 0
    }

    pub const fn contains(self, other: Self) -> bool {
        (self.0 & other.0) == other.0
    }

    pub const fn has_any(self, other: Self) -> bool {
        (self.0 & other.0) != 0
    }

    pub const fn union(self, other: Self) -> Self {
        Self(self.0 | other.0)
    }

    pub fn insert(&mut self, other: Self) {
        self.0 |= other.0;
    }

    pub fn remove(&mut self, other: Self) {
        self.0 &= !other.0;
    }

    /// 统计互斥主操作标志（PENDING / POST_PENDING / VOID_PENDING / REFUND / VOID_OR_TOMBSTONE）数量。
    pub const fn primary_action_count(self) -> u32 {
        let mask = Self::PENDING.0
            | Self::POST_PENDING.0
            | Self::VOID_PENDING.0
            | Self::REFUND.0
            | Self::VOID_OR_TOMBSTONE.0;
        (self.0 & mask).count_ones()
    }
}

impl BitOr for TransferFlags {
    type Output = Self;

    fn bitor(self, rhs: Self) -> Self::Output {
        Self(self.0 | rhs.0)
    }
}

impl BitOrAssign for TransferFlags {
    fn bitor_assign(&mut self, rhs: Self) {
        self.0 |= rhs.0;
    }
}

impl BitAnd for TransferFlags {
    type Output = Self;

    fn bitand(self, rhs: Self) -> Self::Output {
        Self(self.0 & rhs.0)
    }
}

/// 复式账本转账请求与流水载体。
#[derive(Copy, Clone, Debug, Default, Eq, PartialEq, Serialize, Deserialize)]
pub struct Transfer {
    pub id: u128,
    pub debit_account_id: u128,
    pub credit_account_id: u128,
    pub amount: u128,
    pub pending_id: u128,
    pub timeout_ms: u32,
    pub ledger: u32,
    pub code: u16,
    pub flags: TransferFlags,
    pub user_data_128: u128,
    pub user_data_64: u64,
    pub user_data_32: u32,
    pub timestamp: u64,
}

impl Transfer {
    pub const fn new(
        id: u128,
        debit_account_id: u128,
        credit_account_id: u128,
        amount: u128,
        ledger: u32,
        code: u16,
        flags: TransferFlags,
    ) -> Self {
        Self {
            id,
            debit_account_id,
            credit_account_id,
            amount,
            pending_id: 0,
            timeout_ms: 0,
            ledger,
            code,
            flags,
            user_data_128: 0,
            user_data_64: 0,
            user_data_32: 0,
            timestamp: 0,
        }
    }

    /// 幂等载荷比对，忽略服务端写入的逻辑时间戳。
    pub const fn matches_payload(&self, other: &Self) -> bool {
        self.id == other.id
            && self.debit_account_id == other.debit_account_id
            && self.credit_account_id == other.credit_account_id
            && self.amount == other.amount
            && self.pending_id == other.pending_id
            && self.timeout_ms == other.timeout_ms
            && self.ledger == other.ledger
            && self.code == other.code
            && self.flags.bits() == other.flags.bits()
            && self.user_data_128 == other.user_data_128
            && self.user_data_64 == other.user_data_64
            && self.user_data_32 == other.user_data_32
    }
}

/// 生效流水的语义状态，供持久化层落盘与对账查询使用。
#[derive(Copy, Clone, Debug, Eq, PartialEq, Serialize, Deserialize)]
pub enum TransferStatus {
    Posted,
    Pending { expires_at_ms: Option<u64> },
    PostedFromPending,
    VoidedPending,
    Refunded,
    VoidedOriginal,
    Tombstone,
}
