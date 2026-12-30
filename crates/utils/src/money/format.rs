//! 纯整数千分位格式化：基于 `unsigned_abs` 商余拆分，零 `f64`，正确覆盖 `i64::MIN` 边界。

use super::{Currency, Money};
use std::fmt;

/// 按小数位将最小货币单位整数格式化为无千分位主单位字符串（供表单回显与精确序列化）。
pub fn format_minor_ungrouped_i64(amount: i64, decimals: u8) -> String {
    format_minor_unsigned(
        amount < 0,
        u128::from(amount.unsigned_abs()),
        decimals,
        false,
    )
}

/// 按小数位将最小货币单位整数格式化为带千分位的主单位字符串。
pub fn format_minor_grouped_i64(amount: i64, decimals: u8) -> String {
    format_minor_unsigned(
        amount < 0,
        u128::from(amount.unsigned_abs()),
        decimals,
        true,
    )
}

/// 按小数位将 `i128` 最小货币单位汇总值格式化为带千分位的主单位字符串。
pub fn format_minor_grouped_i128(amount: i128, decimals: u8) -> String {
    format_minor_unsigned(amount < 0, amount.unsigned_abs(), decimals, true)
}

/// 按币种格式化 `i128` 最小货币单位汇总值（带符号或代码，负号在符号之前）。
pub fn format_summary_i128(
    amount: i128,
    currency: Currency,
    show_code: bool,
    force_plus: bool,
) -> String {
    format_summary_scaled_i128(amount, currency, currency.decimals(), show_code, force_plus)
}

/// 同 [`format_summary_i128`]，小数位由调用方给定。
pub fn format_summary_scaled_i128(
    amount: i128,
    currency: Currency,
    decimals: u8,
    show_code: bool,
    force_plus: bool,
) -> String {
    let sign = sign_prefix(amount < 0, amount > 0, force_plus);
    let body = format_minor_unsigned(false, amount.unsigned_abs(), decimals, true);
    attach_currency(sign, &body, currency, show_code)
}

impl Money {
    /// 纯数字千分位格式化，不含货币符号（如 `1,234.56`、`-1,234.56`）。
    pub fn format_plain(&self) -> String {
        format_minor_grouped_i64(self.amount, self.currency.decimals())
    }

    /// 无千分位主单位格式化（如 `1234.56`、`-1234.56`），适合表单输入框回显。
    pub fn format_plain_ungrouped(&self) -> String {
        format_minor_ungrouped_i64(self.amount, self.currency.decimals())
    }

    /// 带货币符号的千分位格式化（如 `$1,234.56`、`-$1,234.56`、`1,234.56 USDT`）。
    pub fn format_with_symbol(&self) -> String {
        let sign = sign_prefix(self.amount < 0, self.amount > 0, false);
        let body = format_minor_unsigned(
            false,
            u128::from(self.amount.unsigned_abs()),
            self.currency.decimals(),
            true,
        );
        attach_currency(sign, &body, self.currency, false)
    }

    /// 带币种代码的千分位格式化（如 `USD 1,234.56`、`-BRL 1,234.56`）。
    pub fn format_with_code(&self) -> String {
        let sign = sign_prefix(self.amount < 0, self.amount > 0, false);
        let body = format_minor_unsigned(
            false,
            u128::from(self.amount.unsigned_abs()),
            self.currency.decimals(),
            true,
        );
        attach_currency(sign, &body, self.currency, true)
    }

    /// 显式正负号与货币符号格式化（正数 `+$1,234.56`、负数 `-$1,234.56`、零 `$0.00`）。
    pub fn format_signed(&self) -> String {
        let sign = sign_prefix(self.amount < 0, self.amount > 0, true);
        let body = format_minor_unsigned(
            false,
            u128::from(self.amount.unsigned_abs()),
            self.currency.decimals(),
            true,
        );
        attach_currency(sign, &body, self.currency, false)
    }

    /// 显式正负号与币种代码格式化（正数 `+USD 1,234.56`、负数 `-USD 1,234.56`、零 `USD 0.00`）。
    pub fn format_signed_with_code(&self) -> String {
        let sign = sign_prefix(self.amount < 0, self.amount > 0, true);
        let body = format_minor_unsigned(
            false,
            u128::from(self.amount.unsigned_abs()),
            self.currency.decimals(),
            true,
        );
        attach_currency(sign, &body, self.currency, true)
    }
}

impl fmt::Display for Money {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str(&self.format_with_symbol())
    }
}

fn sign_prefix(negative: bool, positive: bool, force_plus: bool) -> &'static str {
    if negative {
        "-"
    } else if positive && force_plus {
        "+"
    } else {
        ""
    }
}

fn attach_currency(sign: &str, body: &str, currency: Currency, show_code: bool) -> String {
    if show_code {
        return format!("{sign}{} {body}", currency.code());
    }
    if currency.is_symbol_suffix() {
        format!("{sign}{body} {}", currency.symbol())
    } else if currency.has_distinct_symbol() {
        format!("{sign}{}{body}", currency.symbol())
    } else {
        format!("{sign}{} {body}", currency.code())
    }
}

fn format_minor_unsigned(negative: bool, abs: u128, decimals: u8, grouped: bool) -> String {
    let sign = if negative && abs != 0 { "-" } else { "" };
    if decimals == 0 {
        let whole_str = if grouped {
            insert_thousands_commas(&abs.to_string())
        } else {
            abs.to_string()
        };
        return format!("{sign}{whole_str}");
    }
    let scale = 10u128.pow(u32::from(decimals));
    let whole = abs / scale;
    let frac = abs % scale;
    let whole_str = if grouped {
        insert_thousands_commas(&whole.to_string())
    } else {
        whole.to_string()
    };
    let width = usize::from(decimals);
    format!("{sign}{whole_str}.{frac:0>width$}")
}

fn insert_thousands_commas(digits: &str) -> String {
    let len = digits.len();
    if len <= 3 {
        return digits.to_owned();
    }
    let mut out = String::with_capacity(len + (len - 1) / 3);
    for (idx, ch) in digits.chars().enumerate() {
        if idx > 0 && (len - idx).is_multiple_of(3) {
            out.push(',');
        }
        out.push(ch);
    }
    out
}
