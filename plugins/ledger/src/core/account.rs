//! 复式账本账户模型、标志位与防溢出余额计算。

use std::ops::{BitAnd, BitOr, BitOrAssign};

use serde::{Deserialize, Serialize};

/// 账户约束与生命周期标志位。
#[derive(Copy, Clone, Debug, Default, Eq, PartialEq, Hash, Serialize, Deserialize)]
#[repr(transparent)]
pub struct AccountFlags(u32);

impl AccountFlags {
    pub const NONE: Self = Self(0);
    pub const DEBITS_MUST_NOT_EXCEED_CREDITS: Self = Self(1 << 0);
    pub const CREDITS_MUST_NOT_EXCEED_DEBITS: Self = Self(1 << 1);
    pub const CLOSED: Self = Self(1 << 2);
    pub const RESTRICTED: Self = Self(1 << 3);

    const KNOWN_MASK: u32 = Self::DEBITS_MUST_NOT_EXCEED_CREDITS.0
        | Self::CREDITS_MUST_NOT_EXCEED_DEBITS.0
        | Self::CLOSED.0
        | Self::RESTRICTED.0;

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
}

impl BitOr for AccountFlags {
    type Output = Self;

    fn bitor(self, rhs: Self) -> Self::Output {
        Self(self.0 | rhs.0)
    }
}

impl BitOrAssign for AccountFlags {
    fn bitor_assign(&mut self, rhs: Self) {
        self.0 |= rhs.0;
    }
}

impl BitAnd for AccountFlags {
    type Output = Self;

    fn bitand(self, rhs: Self) -> Self::Output {
        Self(self.0 & rhs.0)
    }
}

/// 复式账本账户，采用四元 `u128` 余额消除浮点误差并区分在途冻结与已入账。
#[derive(Copy, Clone, Debug, Default, Eq, PartialEq, Serialize, Deserialize)]
pub struct Account {
    pub id: u128,
    pub ledger: u32,
    pub code: u16,
    pub flags: AccountFlags,
    pub debits_pending: u128,
    pub debits_posted: u128,
    pub credits_pending: u128,
    pub credits_posted: u128,
    pub user_data_128: u128,
    pub user_data_64: u64,
    pub user_data_32: u32,
    pub timestamp: u64,
}

impl Account {
    pub const fn new(id: u128, ledger: u32, code: u16, flags: AccountFlags) -> Self {
        Self {
            id,
            ledger,
            code,
            flags,
            debits_pending: 0,
            debits_posted: 0,
            credits_pending: 0,
            credits_posted: 0,
            user_data_128: 0,
            user_data_64: 0,
            user_data_32: 0,
            timestamp: 0,
        }
    }

    pub const fn is_closed(&self) -> bool {
        self.flags.contains(AccountFlags::CLOSED)
    }

    pub const fn is_restricted(&self) -> bool {
        self.flags.contains(AccountFlags::RESTRICTED)
    }

    pub const fn total_debits(&self) -> Option<u128> {
        self.debits_posted.checked_add(self.debits_pending)
    }

    pub const fn total_credits(&self) -> Option<u128> {
        self.credits_posted.checked_add(self.credits_pending)
    }

    /// 贷方可用净额：`credits_posted - debits_posted - debits_pending`（下限 0）。
    pub const fn available_credit_balance(&self) -> u128 {
        self.credits_posted
            .saturating_sub(self.debits_posted)
            .saturating_sub(self.debits_pending)
    }

    /// 借方可用净额：`debits_posted - credits_posted - credits_pending`（下限 0）。
    pub const fn available_debit_balance(&self) -> u128 {
        self.debits_posted
            .saturating_sub(self.credits_posted)
            .saturating_sub(self.credits_pending)
    }

    /// 已入账贷方净额（`credits_posted - debits_posted`，下限 0）。
    pub const fn posted_credit_balance(&self) -> u128 {
        self.credits_posted.saturating_sub(self.debits_posted)
    }

    /// 已入账借方净额（`debits_posted - credits_posted`，下限 0）。
    pub const fn posted_debit_balance(&self) -> u128 {
        self.debits_posted.saturating_sub(self.credits_posted)
    }

    /// 有符号已入账净额（`credits_posted - debits_posted`），超出 `i128` 范围返回 `None`。
    pub fn net_posted_balance(&self) -> Option<i128> {
        if self.credits_posted >= self.debits_posted {
            i128::try_from(self.credits_posted - self.debits_posted).ok()
        } else {
            let diff = self.debits_posted - self.credits_posted;
            if diff == (i128::MAX as u128) + 1 {
                Some(i128::MIN)
            } else {
                i128::try_from(diff).ok().map(|v| -v)
            }
        }
    }

    /// 检查是否违反 `DEBITS_MUST_NOT_EXCEED_CREDITS` 或发生借方累加溢出。
    pub const fn violates_debits_cap(&self) -> Option<bool> {
        let Some(total_debits) = self.total_debits() else {
            return None;
        };
        if self
            .flags
            .contains(AccountFlags::DEBITS_MUST_NOT_EXCEED_CREDITS)
        {
            Some(total_debits > self.credits_posted)
        } else {
            Some(false)
        }
    }

    /// 检查是否违反 `CREDITS_MUST_NOT_EXCEED_DEBITS` 或发生贷方累加溢出。
    pub const fn violates_credits_cap(&self) -> Option<bool> {
        let Some(total_credits) = self.total_credits() else {
            return None;
        };
        if self
            .flags
            .contains(AccountFlags::CREDITS_MUST_NOT_EXCEED_DEBITS)
        {
            Some(total_credits > self.debits_posted)
        } else {
            Some(false)
        }
    }

    /// 幂等创建载荷比对，忽略逻辑时间戳与运行期动态余额。
    pub const fn matches_creation_payload(&self, other: &Self) -> bool {
        self.id == other.id
            && self.ledger == other.ledger
            && self.code == other.code
            && self.flags.bits() == other.flags.bits()
            && self.user_data_128 == other.user_data_128
            && self.user_data_64 == other.user_data_64
            && self.user_data_32 == other.user_data_32
    }
}
