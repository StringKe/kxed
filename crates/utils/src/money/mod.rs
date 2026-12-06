//! 工业级多币种整数金额体系：全程以最小货币单位（`i64`）存储、解析、计算与格式化，严禁任何 `f64`。

mod currency;
mod currency_consts;
mod currency_table;
mod format;
mod parse;
#[cfg(test)]
mod tests;

pub use currency::Currency;
pub use format::{
    format_minor_grouped_i128, format_minor_grouped_i64, format_minor_ungrouped_i64,
    format_summary_i128,
};
pub use parse::{parse_minor_units_i128, parse_minor_units_i64};

use serde::{Deserialize, Serialize};
use std::fmt;

/// 金额解析、币种识别与算术运算错误。
#[derive(Clone, Debug, PartialEq, Eq)]
#[non_exhaustive]
pub enum MoneyError {
    /// 十进制字符串格式非法（含科学计数法、`NaN`、非法字符或非法逗号分组）。
    InvalidFormat,
    /// 小数位数超过币种允许的最小单位精度，拒绝隐式截断。
    TooManyDecimalPlaces { max: u8, actual: usize },
    /// 整数最小单位运算或解析超出 `i64`/`i128` 范围。
    Overflow,
    /// 跨币种算术操作被拒绝。
    CurrencyMismatch { left: Currency, right: Currency },
    /// 未识别的内置标准币种代码。
    UnknownCurrency { code: String },
    /// 币种代码格式非法（仅允许 2–8 位 ASCII 字母或数字）。
    InvalidCurrencyCode { code: String },
}

impl fmt::Display for MoneyError {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            Self::InvalidFormat => f.write_str("invalid money decimal format"),
            Self::TooManyDecimalPlaces { max, actual } => {
                write!(
                    f,
                    "too many decimal places: allowed at most {max}, got {actual}"
                )
            }
            Self::Overflow => f.write_str("money arithmetic overflow"),
            Self::CurrencyMismatch { left, right } => {
                write!(f, "currency mismatch: {} vs {}", left.code(), right.code())
            }
            Self::UnknownCurrency { code } => write!(f, "unknown currency code: {code}"),
            Self::InvalidCurrencyCode { code } => write!(f, "invalid currency code: {code}"),
        }
    }
}

impl std::error::Error for MoneyError {}

/// 带币种的整数金额，内部始终以最小货币单位 `i64` 表示（例如 USD 的 cent、JPY 的 yen）。
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash, Serialize, Deserialize)]
pub struct Money {
    amount: i64,
    currency: Currency,
}

impl Money {
    /// 由最小货币单位整数与币种构造金额。
    pub const fn from_minor(amount: i64, currency: Currency) -> Self {
        Self { amount, currency }
    }

    /// 构造指定币种的零金额。
    pub const fn zero(currency: Currency) -> Self {
        Self {
            amount: 0,
            currency,
        }
    }

    /// 返回最小货币单位整数值。
    pub const fn amount(self) -> i64 {
        self.amount
    }

    /// 返回币种。
    pub const fn currency(self) -> Currency {
        self.currency
    }

    pub const fn is_zero(self) -> bool {
        self.amount == 0
    }

    pub const fn is_positive(self) -> bool {
        self.amount > 0
    }

    pub const fn is_negative(self) -> bool {
        self.amount < 0
    }

    /// 同币种安全加法，跨币种返回 `CurrencyMismatch`，溢出返回 `Overflow`。
    pub fn checked_add(self, rhs: Self) -> Result<Self, MoneyError> {
        self.ensure_same_currency(rhs)?;
        let amount = self
            .amount
            .checked_add(rhs.amount)
            .ok_or(MoneyError::Overflow)?;
        Ok(Self::from_minor(amount, self.currency))
    }

    /// 同币种安全减法，跨币种返回 `CurrencyMismatch`，溢出返回 `Overflow`。
    pub fn checked_sub(self, rhs: Self) -> Result<Self, MoneyError> {
        self.ensure_same_currency(rhs)?;
        let amount = self
            .amount
            .checked_sub(rhs.amount)
            .ok_or(MoneyError::Overflow)?;
        Ok(Self::from_minor(amount, self.currency))
    }

    /// 整数倍安全乘法，溢出返回 `Overflow`。
    pub fn checked_mul(self, factor: i64) -> Result<Self, MoneyError> {
        let amount = self
            .amount
            .checked_mul(factor)
            .ok_or(MoneyError::Overflow)?;
        Ok(Self::from_minor(amount, self.currency))
    }

    /// 取反，遇 `i64::MIN` 溢出返回 `Overflow`。
    pub fn checked_neg(self) -> Result<Self, MoneyError> {
        let amount = self.amount.checked_neg().ok_or(MoneyError::Overflow)?;
        Ok(Self::from_minor(amount, self.currency))
    }

    /// 绝对值，遇 `i64::MIN` 溢出返回 `Overflow`。
    pub fn checked_abs(self) -> Result<Self, MoneyError> {
        let amount = self.amount.checked_abs().ok_or(MoneyError::Overflow)?;
        Ok(Self::from_minor(amount, self.currency))
    }

    /// 使用 `i128` 累加同币种金额列表，避免大额汇总中间溢出；遇到跨币种立即返回 `CurrencyMismatch`。
    pub fn checked_sum_i128(
        items: impl IntoIterator<Item = Self>,
    ) -> Result<Option<(i128, Currency)>, MoneyError> {
        let mut iter = items.into_iter();
        let Some(first) = iter.next() else {
            return Ok(None);
        };
        let currency = first.currency;
        let mut total = i128::from(first.amount);
        for item in iter {
            if item.currency != currency {
                return Err(MoneyError::CurrencyMismatch {
                    left: currency,
                    right: item.currency,
                });
            }
            total = total
                .checked_add(i128::from(item.amount))
                .ok_or(MoneyError::Overflow)?;
        }
        Ok(Some((total, currency)))
    }

    /// 同币种求和并安全收敛回 `Money`（`i128` 中间累加，最终范围检查 `i64`）。
    pub fn checked_sum(
        items: impl IntoIterator<Item = Self>,
    ) -> Result<Option<Self>, MoneyError> {
        let Some((total, currency)) = Self::checked_sum_i128(items)? else {
            return Ok(None);
        };
        let amount = i64::try_from(total).map_err(|_| MoneyError::Overflow)?;
        Ok(Some(Self::from_minor(amount, currency)))
    }

    fn ensure_same_currency(self, rhs: Self) -> Result<(), MoneyError> {
        if self.currency != rhs.currency {
            return Err(MoneyError::CurrencyMismatch {
                left: self.currency,
                right: rhs.currency,
            });
        }
        Ok(())
    }
}
