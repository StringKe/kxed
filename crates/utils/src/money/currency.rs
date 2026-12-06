//! 内置主流币种定义：ISO 4217 代码、货币符号、最小货币单位小数位与前缀/后缀布局。

use super::MoneyError;
use serde::{Deserialize, Deserializer, Serialize, Serializer};
use std::fmt;
use std::str::FromStr;

/// 内置主流币种（面向多国增长与跨境账务，严禁浮点配置）。
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash, PartialOrd, Ord)]
#[allow(clippy::upper_case_acronyms)]
pub enum Currency {
    USD,
    CNY,
    BRL,
    INR,
    PHP,
    IDR,
    AED,
    EUR,
    GBP,
    JPY,
    KRW,
    SGD,
    HKD,
    THB,
    VND,
    USDT,
}

impl Currency {
    /// 全部内置币种列表。
    pub const ALL: [Currency; 16] = [
        Currency::USD,
        Currency::CNY,
        Currency::BRL,
        Currency::INR,
        Currency::PHP,
        Currency::IDR,
        Currency::AED,
        Currency::EUR,
        Currency::GBP,
        Currency::JPY,
        Currency::KRW,
        Currency::SGD,
        Currency::HKD,
        Currency::THB,
        Currency::VND,
        Currency::USDT,
    ];

    /// 标准币种代码（大写 ISO 4217 或稳定币代码）。
    pub const fn code(self) -> &'static str {
        match self {
            Self::USD => "USD",
            Self::CNY => "CNY",
            Self::BRL => "BRL",
            Self::INR => "INR",
            Self::PHP => "PHP",
            Self::IDR => "IDR",
            Self::AED => "AED",
            Self::EUR => "EUR",
            Self::GBP => "GBP",
            Self::JPY => "JPY",
            Self::KRW => "KRW",
            Self::SGD => "SGD",
            Self::HKD => "HKD",
            Self::THB => "THB",
            Self::VND => "VND",
            Self::USDT => "USDT",
        }
    }

    /// 展示用货币符号。
    pub const fn symbol(self) -> &'static str {
        match self {
            Self::USD => "$",
            Self::CNY => "¥",
            Self::BRL => "R$",
            Self::INR => "₹",
            Self::PHP => "₱",
            Self::IDR => "Rp",
            Self::AED => "AED ",
            Self::EUR => "€",
            Self::GBP => "£",
            Self::JPY => "¥",
            Self::KRW => "₩",
            Self::SGD => "S$",
            Self::HKD => "HK$",
            Self::THB => "฿",
            Self::VND => "₫",
            Self::USDT => "USDT",
        }
    }

    /// 最小货币单位对应的小数位数（0 位或 2 位）。
    pub const fn decimals(self) -> u8 {
        match self {
            Self::JPY | Self::KRW | Self::VND => 0,
            Self::USD
            | Self::CNY
            | Self::BRL
            | Self::INR
            | Self::PHP
            | Self::IDR
            | Self::AED
            | Self::EUR
            | Self::GBP
            | Self::SGD
            | Self::HKD
            | Self::THB
            | Self::USDT => 2,
        }
    }

    /// 符号是否习惯放在数字之后（例如 `1,234.56 USDT`）。
    pub const fn is_symbol_suffix(self) -> bool {
        matches!(self, Self::USDT)
    }

    /// 按币种代码查找（忽略前后空白与大小写）。
    pub fn from_code(code: &str) -> Result<Self, MoneyError> {
        let trimmed = code.trim();
        if trimmed.eq_ignore_ascii_case("USD") {
            return Ok(Self::USD);
        }
        if trimmed.eq_ignore_ascii_case("CNY") {
            return Ok(Self::CNY);
        }
        if trimmed.eq_ignore_ascii_case("BRL") {
            return Ok(Self::BRL);
        }
        if trimmed.eq_ignore_ascii_case("INR") {
            return Ok(Self::INR);
        }
        if trimmed.eq_ignore_ascii_case("PHP") {
            return Ok(Self::PHP);
        }
        if trimmed.eq_ignore_ascii_case("IDR") {
            return Ok(Self::IDR);
        }
        if trimmed.eq_ignore_ascii_case("AED") {
            return Ok(Self::AED);
        }
        if trimmed.eq_ignore_ascii_case("EUR") {
            return Ok(Self::EUR);
        }
        if trimmed.eq_ignore_ascii_case("GBP") {
            return Ok(Self::GBP);
        }
        if trimmed.eq_ignore_ascii_case("JPY") {
            return Ok(Self::JPY);
        }
        if trimmed.eq_ignore_ascii_case("KRW") {
            return Ok(Self::KRW);
        }
        if trimmed.eq_ignore_ascii_case("SGD") {
            return Ok(Self::SGD);
        }
        if trimmed.eq_ignore_ascii_case("HKD") {
            return Ok(Self::HKD);
        }
        if trimmed.eq_ignore_ascii_case("THB") {
            return Ok(Self::THB);
        }
        if trimmed.eq_ignore_ascii_case("VND") {
            return Ok(Self::VND);
        }
        if trimmed.eq_ignore_ascii_case("USDT") {
            return Ok(Self::USDT);
        }
        Err(MoneyError::UnknownCurrency {
            code: trimmed.to_owned(),
        })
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
        Self::from_code(s)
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
        Self::from_code(&raw).map_err(serde::de::Error::custom)
    }
}
