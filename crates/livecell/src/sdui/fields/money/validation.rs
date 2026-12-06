//! `MoneyInput` 零 `f64` 定点数校验、主单位回显与最小单位整数提交转换。

use crate::sdui::schema::ClosureCtx;
use kxed_utils::money::{
    format_minor_ungrouped_i64, parse_minor_units_i128, parse_minor_units_i64, MoneyError,
};
use serde_json::Value;
use std::cmp::Ordering;

pub(super) fn validate_money_value(
    ctx: &ClosureCtx<'_>,
    value: Option<&Value>,
    scale: u8,
    submit_minor: bool,
) -> Result<(), String> {
    if submit_minor && matches!(value, Some(Value::Number(num)) if num.as_i64().is_some()) {
        return Ok(());
    }
    let Some(text) = non_empty_text(ctx, value)? else {
        return Ok(());
    };
    let res = if submit_minor {
        parse_minor_units_i64(text, scale).map(|_| ())
    } else {
        parse_minor_units_i128(text, scale).map(|_| ())
    };
    match res {
        Ok(()) => Ok(()),
        Err(MoneyError::TooManyDecimalPlaces { .. }) => Err(ctx.sdui_with(
            "sdui-rule-money-scale",
            &[("scale", i64::from(scale).into())],
        )),
        Err(_) => Err(ctx.sdui("sdui-rule-money-invalid")),
    }
}

pub(super) fn validate_money_min(
    ctx: &ClosureCtx<'_>,
    value: Option<&Value>,
    floor: &str,
    scale: u8,
    submit_minor: bool,
) -> Result<(), String> {
    if floor.is_empty() {
        return Ok(());
    }
    let Some(actual) = extract_comparable_decimal(ctx, value, scale, submit_minor)? else {
        return Ok(());
    };
    let Some(bound) = Decimal::parse(floor) else {
        return Ok(());
    };
    if actual.cmp_exact(&bound) == Ordering::Less {
        return Err(ctx.sdui_with("sdui-rule-money-min", &[("min", floor.into())]));
    }
    Ok(())
}

pub(super) fn validate_money_max(
    ctx: &ClosureCtx<'_>,
    value: Option<&Value>,
    ceiling: &str,
    scale: u8,
    submit_minor: bool,
) -> Result<(), String> {
    if ceiling.is_empty() {
        return Ok(());
    }
    let Some(actual) = extract_comparable_decimal(ctx, value, scale, submit_minor)? else {
        return Ok(());
    };
    let Some(bound) = Decimal::parse(ceiling) else {
        return Ok(());
    };
    if actual.cmp_exact(&bound) == Ordering::Greater {
        return Err(ctx.sdui_with("sdui-rule-money-max", &[("max", ceiling.into())]));
    }
    Ok(())
}

/// 区分 store 中 JSON 值类型防止二次除以 100：`Value::Number(i64)` 转为 `"12.34"` 回显，`Value::String` 按主单位原样处理。
pub(super) fn hydrate_display_value(
    raw_value: &str,
    store_value: Option<&Value>,
    scale: u8,
    submit_minor: bool,
) -> String {
    if submit_minor {
        if let Some(Value::Number(num)) = store_value {
            if let Some(minor) = num.as_i64() {
                return format_minor_ungrouped_i64(minor, scale);
            }
        }
    }
    pad_to_scale(raw_value, scale)
}

/// 将用户提交的主单位字符串无损转换为最小货币单位 `Value::Number(i64)`；已是整数时直接透传。
pub(super) fn dehydrate_minor_units(ctx: &ClosureCtx<'_>, scale: u8) -> Value {
    let field_name = ctx.name();
    if let Some(Value::Number(num)) = ctx.get(field_name) {
        if let Some(minor) = num.as_i64() {
            return Value::Number(minor.into());
        }
    }
    let text = ctx.state().unwrap_or_default().trim();
    if text.is_empty() {
        return Value::Null;
    }
    match parse_minor_units_i64(text, scale) {
        Ok(minor) => Value::Number(minor.into()),
        Err(_) => Value::String(text.to_owned()),
    }
}

pub(super) fn pad_to_scale(value: &str, scale: u8) -> String {
    let Some(parsed) = Decimal::parse(value) else {
        return value.to_owned();
    };
    let places = usize::from(scale);
    if places == 0 || parsed.frac.len() >= places {
        return value.trim().to_owned();
    }
    let sign = if parsed.negative { "-" } else { "" };
    format!("{sign}{}.{:0<places$}", parsed.whole, parsed.frac)
}

fn extract_comparable_decimal(
    ctx: &ClosureCtx<'_>,
    value: Option<&Value>,
    scale: u8,
    submit_minor: bool,
) -> Result<Option<Decimal>, String> {
    if submit_minor {
        if let Some(Value::Number(num)) = value {
            if let Some(minor) = num.as_i64() {
                let text = format_minor_ungrouped_i64(minor, scale);
                return Ok(Decimal::parse(&text));
            }
        }
    }
    let Some(text) = non_empty_text(ctx, value)? else {
        return Ok(None);
    };
    Ok(Decimal::parse(text))
}

fn non_empty_text<'a>(
    ctx: &ClosureCtx<'_>,
    value: Option<&'a Value>,
) -> Result<Option<&'a str>, String> {
    match value {
        None | Some(Value::Null) => Ok(None),
        Some(Value::String(text)) if text.trim().is_empty() => Ok(None),
        Some(Value::String(text)) => Ok(Some(text.as_str())),
        Some(_) => Err(ctx.sdui("sdui-rule-money-invalid")),
    }
}

#[derive(Clone, Debug, PartialEq, Eq)]
struct Decimal {
    negative: bool,
    whole: String,
    frac: String,
}

impl Decimal {
    fn parse(text: &str) -> Option<Self> {
        let text = text.trim();
        if text.is_empty() {
            return None;
        }
        let (negative, unsigned) = if let Some(rest) = text.strip_prefix('-') {
            (true, rest)
        } else if let Some(rest) = text.strip_prefix('+') {
            (false, rest)
        } else {
            (false, text)
        };
        let (whole_raw, frac_raw) = match unsigned.split_once('.') {
            Some((w, f)) => {
                if f.is_empty() || f.contains('.') {
                    return None;
                }
                (w, f)
            }
            None => (unsigned, ""),
        };
        let whole_clean = whole_raw.replace(',', "");
        if whole_clean.is_empty()
            || !whole_clean.bytes().all(|byte| byte.is_ascii_digit())
            || !frac_raw.bytes().all(|byte| byte.is_ascii_digit())
        {
            return None;
        }
        let trimmed_whole = whole_clean.trim_start_matches('0');
        let whole = if trimmed_whole.is_empty() {
            "0".to_string()
        } else {
            trimmed_whole.to_string()
        };
        let is_zero = whole == "0" && frac_raw.bytes().all(|byte| byte == b'0');
        Some(Self {
            negative: negative && !is_zero,
            whole,
            frac: frac_raw.to_string(),
        })
    }

    fn cmp_exact(&self, other: &Self) -> Ordering {
        match (self.negative, other.negative) {
            (true, false) => Ordering::Less,
            (false, true) => Ordering::Greater,
            (false, false) => self.cmp_magnitude(other),
            (true, true) => other.cmp_magnitude(self),
        }
    }

    fn cmp_magnitude(&self, other: &Self) -> Ordering {
        self.whole
            .len()
            .cmp(&other.whole.len())
            .then_with(|| self.whole.cmp(&other.whole))
            .then_with(|| {
                let len = self.frac.len().max(other.frac.len());
                for idx in 0..len {
                    let a = self.frac.as_bytes().get(idx).copied().unwrap_or(b'0');
                    let b = other.frac.as_bytes().get(idx).copied().unwrap_or(b'0');
                    match a.cmp(&b) {
                        Ordering::Equal => continue,
                        ord => return ord,
                    }
                }
                Ordering::Equal
            })
    }
}
