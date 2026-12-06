//! 纯整数按位十进制解析：零 `f64`，拒绝科学计数法、`NaN`、非法逗号与超位隐式截断。

use super::{Currency, Money, MoneyError};

const MAX_SUPPORTED_DECIMALS: u8 = 18;

/// 将十进制金额字符串精确解析为最小货币单位整数（`i64`）。
pub fn parse_minor_units_i64(input: &str, decimals: u8) -> Result<i64, MoneyError> {
    if decimals > MAX_SUPPORTED_DECIMALS {
        return Err(MoneyError::Overflow);
    }
    let (negative, magnitude) = parse_unsigned_magnitude(input, decimals)?;
    if negative {
        let min_mag = i64::MIN.unsigned_abs();
        if magnitude > min_mag {
            return Err(MoneyError::Overflow);
        }
        if magnitude == min_mag {
            return Ok(i64::MIN);
        }
        Ok(-(magnitude as i64))
    } else {
        i64::try_from(magnitude).map_err(|_| MoneyError::Overflow)
    }
}

/// 将十进制金额字符串精确解析为最小货币单位整数（`i128`，用于大额汇总与表单边界比对）。
pub fn parse_minor_units_i128(input: &str, decimals: u8) -> Result<i128, MoneyError> {
    if decimals > MAX_SUPPORTED_DECIMALS {
        return Err(MoneyError::Overflow);
    }
    let (negative, magnitude) = parse_unsigned_magnitude_u128(input, decimals)?;
    if negative {
        let min_mag = i128::MIN.unsigned_abs();
        if magnitude > min_mag {
            return Err(MoneyError::Overflow);
        }
        if magnitude == min_mag {
            return Ok(i128::MIN);
        }
        Ok(-(magnitude as i128))
    } else {
        i128::try_from(magnitude).map_err(|_| MoneyError::Overflow)
    }
}

impl Money {
    /// 按指定币种精确解析十进制金额字符串，拒绝超位截断与浮点格式。
    pub fn parse(input: &str, currency: Currency) -> Result<Self, MoneyError> {
        let amount = parse_minor_units_i64(input, currency.decimals())?;
        Ok(Self::from_minor(amount, currency))
    }
}

fn parse_unsigned_magnitude(input: &str, decimals: u8) -> Result<(bool, u64), MoneyError> {
    let (negative, whole_str, frac_str) = split_decimal_parts(input, decimals)?;
    let mut acc: u64 = 0;
    for byte in whole_str.bytes() {
        if byte == b',' {
            continue;
        }
        let digit = u64::from(byte - b'0');
        acc = acc
            .checked_mul(10)
            .and_then(|v| v.checked_add(digit))
            .ok_or(MoneyError::Overflow)?;
    }
    for byte in frac_str.bytes() {
        let digit = u64::from(byte - b'0');
        acc = acc
            .checked_mul(10)
            .and_then(|v| v.checked_add(digit))
            .ok_or(MoneyError::Overflow)?;
    }
    for _ in frac_str.len()..usize::from(decimals) {
        acc = acc.checked_mul(10).ok_or(MoneyError::Overflow)?;
    }
    Ok((negative && acc != 0, acc))
}

fn parse_unsigned_magnitude_u128(input: &str, decimals: u8) -> Result<(bool, u128), MoneyError> {
    let (negative, whole_str, frac_str) = split_decimal_parts(input, decimals)?;
    let mut acc: u128 = 0;
    for byte in whole_str.bytes() {
        if byte == b',' {
            continue;
        }
        let digit = u128::from(byte - b'0');
        acc = acc
            .checked_mul(10)
            .and_then(|v| v.checked_add(digit))
            .ok_or(MoneyError::Overflow)?;
    }
    for byte in frac_str.bytes() {
        let digit = u128::from(byte - b'0');
        acc = acc
            .checked_mul(10)
            .and_then(|v| v.checked_add(digit))
            .ok_or(MoneyError::Overflow)?;
    }
    for _ in frac_str.len()..usize::from(decimals) {
        acc = acc.checked_mul(10).ok_or(MoneyError::Overflow)?;
    }
    Ok((negative && acc != 0, acc))
}

fn split_decimal_parts(input: &str, decimals: u8) -> Result<(bool, &str, &str), MoneyError> {
    let trimmed = input.trim();
    if trimmed.is_empty() {
        return Err(MoneyError::InvalidFormat);
    }
    let (negative, unsigned) = if let Some(rest) = trimmed.strip_prefix('-') {
        (true, rest)
    } else if let Some(rest) = trimmed.strip_prefix('+') {
        (false, rest)
    } else {
        (false, trimmed)
    };
    if unsigned.is_empty() {
        return Err(MoneyError::InvalidFormat);
    }
    let (whole_raw, frac_raw) = match unsigned.split_once('.') {
        Some((w, f)) => {
            if f.is_empty() || f.contains('.') {
                return Err(MoneyError::InvalidFormat);
            }
            (w, f)
        }
        None => (unsigned, ""),
    };
    validate_whole_part(whole_raw)?;
    if !frac_raw.bytes().all(|b| b.is_ascii_digit()) {
        return Err(MoneyError::InvalidFormat);
    }
    if frac_raw.len() > usize::from(decimals) {
        return Err(MoneyError::TooManyDecimalPlaces {
            max: decimals,
            actual: frac_raw.len(),
        });
    }
    Ok((negative, whole_raw, frac_raw))
}

/// 校验整数部分：允许纯数字或标准千分位分组（如 `1,234,567`），拒绝非法逗号位置。
fn validate_whole_part(whole: &str) -> Result<(), MoneyError> {
    if whole.is_empty() {
        return Err(MoneyError::InvalidFormat);
    }
    if !whole.contains(',') {
        if whole.bytes().all(|b| b.is_ascii_digit()) {
            return Ok(());
        }
        return Err(MoneyError::InvalidFormat);
    }
    let mut groups = whole.split(',');
    let first = groups.next().ok_or(MoneyError::InvalidFormat)?;
    if first.is_empty() || first.len() > 3 || !first.bytes().all(|b| b.is_ascii_digit()) {
        return Err(MoneyError::InvalidFormat);
    }
    for group in groups {
        if group.len() != 3 || !group.bytes().all(|b| b.is_ascii_digit()) {
            return Err(MoneyError::InvalidFormat);
        }
    }
    Ok(())
}
