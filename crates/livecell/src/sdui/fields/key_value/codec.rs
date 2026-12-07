//! `KeyValue` 的结构化编解码与校验：支持 JSON object 双向读写、受限键选项与定点数币种金额。

use super::KeyValueEntry;
use crate::sdui::fields::SelectOption;
use crate::sdui::schema::ClosureCtx;
use kxed_utils::money::{
    format_minor_ungrouped_i64, parse_minor_units_i128, parse_minor_units_i64, Currency, MoneyError,
};
use serde_json::{Map, Value};
use std::collections::BTreeSet;

#[derive(Clone, Copy, Debug)]
pub(super) struct KeyValueMoneyConfig {
    pub scale: u8,
    pub minor_units: bool,
}

impl Default for KeyValueMoneyConfig {
    fn default() -> Self {
        Self {
            scale: 2,
            minor_units: true,
        }
    }
}

#[derive(Clone, Default)]
pub(super) struct KeyValueConfig {
    pub as_object: bool,
    pub unique_keys: bool,
    pub money: Option<KeyValueMoneyConfig>,
    pub key_options: Option<Vec<SelectOption>>,
}

/// 键为合法币种代码时采用该币种小数位（如 JPY 为 0），否则回退字段默认小数位。
pub(super) fn resolve_scale(key: &str, default_scale: u8) -> u8 {
    Currency::custom(key.trim())
        .map(|currency| currency.decimals())
        .unwrap_or(default_scale)
}

pub(super) fn format_display_value(
    key: &str,
    raw: Option<&Value>,
    money: Option<KeyValueMoneyConfig>,
) -> String {
    let Some(raw) = raw else {
        return String::new();
    };
    if let Some(money) = money {
        if money.minor_units {
            if let Some(minor) = raw.as_i64() {
                return format_minor_ungrouped_i64(minor, resolve_scale(key, money.scale));
            }
        }
    }
    match raw {
        Value::Null => String::new(),
        Value::String(text) => text.clone(),
        Value::Number(num) => num.to_string(),
        Value::Bool(flag) => flag.to_string(),
        other => other.to_string(),
    }
}

/// 从 store 值提取行列表；`Value::Object` 标记为 `declared = true`，供 runtime 在编辑时物化为行数组。
pub(super) fn entries_from_store(
    stored: &Value,
    money: Option<KeyValueMoneyConfig>,
) -> Option<(Vec<KeyValueEntry>, bool)> {
    match stored {
        Value::Array(items) => {
            let entries = items
                .iter()
                .map(|item| {
                    let key = item.get("key").and_then(Value::as_str).unwrap_or_default();
                    let value = format_display_value(key, item.get("value"), money);
                    KeyValueEntry::new(key.to_owned(), value)
                })
                .collect();
            Some((entries, false))
        }
        Value::Object(map) => {
            let entries = map
                .iter()
                .map(|(key, val)| {
                    let value = format_display_value(key, Some(val), money);
                    KeyValueEntry::new(key.clone(), value)
                })
                .collect();
            Some((entries, true))
        }
        _ => None,
    }
}

pub(super) fn validate_key_value(
    ctx: &ClosureCtx<'_>,
    value: Option<&Value>,
    cfg: &KeyValueConfig,
) -> Result<(), String> {
    let Some(value) = value else {
        return Ok(());
    };
    if value.is_null() {
        return Ok(());
    }
    let pairs = extract_pairs(value).ok_or_else(|| ctx.sdui("sdui-rule-in"))?;
    let check_unique = cfg.unique_keys || cfg.as_object;
    let allowed: Option<BTreeSet<String>> = cfg
        .key_options
        .as_ref()
        .map(|opts| opts.iter().map(|opt| opt.value.get(ctx)).collect());
    let mut seen = BTreeSet::new();

    for (raw_key, raw_val) in pairs {
        let key = raw_key.trim();
        if key.is_empty() {
            continue;
        }
        if check_unique && !seen.insert(key.to_owned()) {
            return Err(ctx.sdui("sdui-rule-distinct-tags"));
        }
        if let Some(allowed) = &allowed {
            if !allowed.contains(key) {
                return Err(ctx.sdui_with("sdui-rule-unknown-item", &[("item", key.into())]));
            }
        }
        if let Some(money) = cfg.money {
            validate_money_cell(ctx, key, raw_val, money)?;
        }
    }
    Ok(())
}

pub(super) fn dehydrate_key_value(raw: Option<&Value>, cfg: &KeyValueConfig) -> Value {
    let Some(raw) = raw else {
        return if cfg.as_object {
            Value::Object(Map::new())
        } else {
            Value::Null
        };
    };
    if !cfg.as_object && cfg.money.is_none() {
        return raw.clone();
    }
    if cfg.as_object {
        let Some(pairs) = extract_pairs(raw) else {
            return raw.clone();
        };
        let skip_null_money = cfg.money.is_some_and(|money| money.minor_units);
        let mut out = Map::new();
        for (raw_key, raw_val) in pairs {
            let key = raw_key.trim();
            if key.is_empty() {
                continue;
            }
            let dehydrated = dehydrate_cell(key, raw_val, cfg.money);
            if skip_null_money && dehydrated.is_null() {
                continue;
            }
            out.insert(key.to_owned(), dehydrated);
        }
        return Value::Object(out);
    }
    let Some(money) = cfg.money else {
        return raw.clone();
    };
    match raw {
        Value::Array(items) => {
            let mapped = items
                .iter()
                .map(|item| {
                    let Some(obj) = item.as_object() else {
                        return item.clone();
                    };
                    let mut next = obj.clone();
                    let key = obj
                        .get("key")
                        .and_then(Value::as_str)
                        .unwrap_or_default()
                        .trim();
                    if obj.get("key").and_then(Value::as_str).is_some() {
                        next.insert("key".to_owned(), Value::String(key.to_owned()));
                    }
                    if let Some(val) = obj.get("value") {
                        next.insert("value".to_owned(), dehydrate_cell(key, val, Some(money)));
                    }
                    Value::Object(next)
                })
                .collect();
            Value::Array(mapped)
        }
        other => other.clone(),
    }
}

fn extract_pairs(value: &Value) -> Option<Vec<(String, &Value)>> {
    match value {
        Value::Array(items) => {
            let mut pairs = Vec::with_capacity(items.len());
            for item in items {
                let obj = item.as_object()?;
                let key = obj
                    .get("key")
                    .and_then(Value::as_str)
                    .unwrap_or_default()
                    .to_owned();
                let val = obj.get("value").unwrap_or(&Value::Null);
                pairs.push((key, val));
            }
            Some(pairs)
        }
        Value::Object(map) => Some(map.iter().map(|(k, v)| (k.clone(), v)).collect()),
        _ => None,
    }
}

fn validate_money_cell(
    ctx: &ClosureCtx<'_>,
    key: &str,
    raw: &Value,
    money: KeyValueMoneyConfig,
) -> Result<(), String> {
    if raw.is_null() {
        return Ok(());
    }
    if money.minor_units && matches!(raw, Value::Number(num) if num.as_i64().is_some()) {
        return Ok(());
    }
    let Some(text) = raw.as_str() else {
        return Err(ctx.sdui("sdui-rule-money-invalid"));
    };
    let trimmed = text.trim();
    if trimmed.is_empty() {
        return Ok(());
    }
    let scale = resolve_scale(key, money.scale);
    let parsed = if money.minor_units {
        parse_minor_units_i64(trimmed, scale).map(|_| ())
    } else {
        parse_minor_units_i128(trimmed, scale).map(|_| ())
    };
    match parsed {
        Ok(()) => Ok(()),
        Err(MoneyError::TooManyDecimalPlaces { .. }) => Err(ctx.sdui_with(
            "sdui-rule-money-scale",
            &[("scale", i64::from(scale).into())],
        )),
        Err(_) => Err(ctx.sdui("sdui-rule-money-invalid")),
    }
}

fn dehydrate_cell(key: &str, raw: &Value, money: Option<KeyValueMoneyConfig>) -> Value {
    let Some(money) = money else {
        return match raw {
            Value::Null => Value::String(String::new()),
            Value::String(text) => Value::String(text.clone()),
            other => Value::String(other.to_string()),
        };
    };
    if !money.minor_units {
        return match raw {
            Value::Null => Value::String(String::new()),
            Value::String(text) => Value::String(text.trim().to_owned()),
            other => Value::String(other.to_string()),
        };
    }
    if let Some(minor) = raw.as_i64() {
        return Value::Number(minor.into());
    }
    let text = raw.as_str().unwrap_or_default().trim();
    if text.is_empty() {
        return Value::Null;
    }
    match parse_minor_units_i64(text, resolve_scale(key, money.scale)) {
        Ok(minor) => Value::Number(minor.into()),
        Err(_) => Value::String(text.to_owned()),
    }
}
