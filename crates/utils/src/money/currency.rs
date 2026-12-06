//! 币种定义：完整内置 ISO 4217 活跃标准币种与常见稳定币，同时支持合法自定义币种码（`[A-Z0-9]{2,8}`）。

use super::currency_table::{lookup_meta, BUILTIN_CURRENCIES};
use super::MoneyError;
use serde::{Deserialize, Deserializer, Serialize, Serializer};
use std::fmt;
use std::str::FromStr;

const MIN_CODE_LEN: usize = 2;
const MAX_CODE_LEN: usize = 8;
const DEFAULT_CUSTOM_DECIMALS: u8 = 2;

/// 币种标识（值拷贝、零堆分配）：内置全量活跃 ISO 4217 币种与常见稳定币，并支持 2–8 位合法自定义币种码。
#[derive(Clone, Copy, PartialEq, Eq, Hash, PartialOrd, Ord)]
pub struct Currency {
    code: [u8; MAX_CODE_LEN],
    len: u8,
}

impl Currency {
    /// 编译期由合法大写 ASCII 币种码构造 `Currency`（长度 2–8，仅允许 `A-Z` 与 `0-9`）。
    pub const fn from_static(code: &str) -> Self {
        let bytes = code.as_bytes();
        assert!(
            bytes.len() >= MIN_CODE_LEN && bytes.len() <= MAX_CODE_LEN,
            "currency code length must be between 2 and 8"
        );
        let mut buf = [0u8; MAX_CODE_LEN];
        let mut idx = 0;
        while idx < bytes.len() {
            let b = bytes[idx];
            assert!(
                b.is_ascii_uppercase() || b.is_ascii_digit(),
                "currency code must be uppercase ASCII alphanumeric"
            );
            buf[idx] = b;
            idx += 1;
        }
        Self {
            code: buf,
            len: bytes.len() as u8,
        }
    }

    /// 标准化大写币种代码（ISO 4217、稳定币或 2–8 位自定义代码）。
    pub const fn code(&self) -> &str {
        let slice = self.code.split_at(self.len as usize).0;
        match std::str::from_utf8(slice) {
            Ok(text) => text,
            Err(_) => unreachable!(),
        }
    }

    /// 展示用货币符号；无专属符号或自定义币种时返回币种代码本身。
    pub fn symbol(&self) -> &str {
        match lookup_meta(self.code()) {
            Some(meta) if !meta.symbol.is_empty() => meta.symbol,
            _ => self.code(),
        }
    }

    /// 最小货币单位对应的小数位数（标准币种为 0、2 或 3 位，自定义币种默认 2 位）。
    pub fn decimals(&self) -> u8 {
        lookup_meta(self.code()).map_or(DEFAULT_CUSTOM_DECIMALS, |meta| meta.decimals)
    }

    /// 符号是否习惯放在数字之后（例如 `1,234.56 USDT`、`1,234.56 USDC`）。
    pub fn is_symbol_suffix(&self) -> bool {
        lookup_meta(self.code()).is_some_and(|meta| meta.suffix)
    }

    /// 是否为内置标准币种（ISO 4217 活跃币种或内置稳定币）。
    pub fn is_builtin(&self) -> bool {
        lookup_meta(self.code()).is_some()
    }

    /// 内置币种是否配置了专属符号；返回 `false` 时格式化默认采用 `<code> <amount>` 前缀。
    pub(crate) fn has_distinct_symbol(&self) -> bool {
        lookup_meta(self.code()).is_some_and(|meta| !meta.symbol.is_empty())
    }

    /// 按内置标准币种表查找（忽略前后空格与大小写）；未命中内置表返回 `UnknownCurrency`。
    pub fn from_code(code: &str) -> Result<Self, MoneyError> {
        let trimmed = code.trim_matches(' ');
        let Some(candidate) = normalize_code(trimmed) else {
            return Err(MoneyError::UnknownCurrency {
                code: trimmed.to_owned(),
            });
        };
        if lookup_meta(candidate.code()).is_some() {
            Ok(candidate)
        } else {
            Err(MoneyError::UnknownCurrency {
                code: trimmed.to_owned(),
            })
        }
    }

    /// 全部内置标准币种（ISO 4217 活跃币种与内置稳定币），按代码 ASCII 升序迭代。
    pub fn builtin() -> impl ExactSizeIterator<Item = Self> {
        BUILTIN_CURRENCIES
            .iter()
            .map(|meta| Self::from_static(meta.code))
    }

    /// 构造合法自定义币种（忽略前后空格并转大写，严格校验 `[A-Z0-9]{2,8}`）；若命中内置表则自动具备标准元数据。
    pub fn custom(code: &str) -> Result<Self, MoneyError> {
        let trimmed = code.trim_matches(' ');
        normalize_code(trimmed).ok_or_else(|| MoneyError::InvalidCurrencyCode {
            code: trimmed.to_owned(),
        })
    }
}

fn normalize_code(trimmed: &str) -> Option<Currency> {
    let bytes = trimmed.as_bytes();
    if bytes.len() < MIN_CODE_LEN || bytes.len() > MAX_CODE_LEN {
        return None;
    }
    let mut buf = [0u8; MAX_CODE_LEN];
    for (idx, &byte) in bytes.iter().enumerate() {
        if !byte.is_ascii_alphanumeric() {
            return None;
        }
        buf[idx] = byte.to_ascii_uppercase();
    }
    Some(Currency {
        code: buf,
        len: bytes.len() as u8,
    })
}

impl fmt::Debug for Currency {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.debug_tuple("Currency").field(&self.code()).finish()
    }
}

impl fmt::Display for Currency {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str(self.code())
    }
}

impl FromStr for Currency {
    type Err = MoneyError;

    fn from_str(s: &str) -> Result<Self, Self::Err> {
        Self::custom(s)
    }
}

impl Serialize for Currency {
    fn serialize<S: Serializer>(&self, serializer: S) -> Result<S::Ok, S::Error> {
        serializer.serialize_str(self.code())
    }
}

impl<'de> Deserialize<'de> for Currency {
    fn deserialize<D: Deserializer<'de>>(deserializer: D) -> Result<Self, D::Error> {
        let raw = String::deserialize(deserializer)?;
        Self::custom(&raw).map_err(serde::de::Error::custom)
    }
}
