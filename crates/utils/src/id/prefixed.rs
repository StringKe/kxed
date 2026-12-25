use super::radix::{
    RadixCodec, obfuscated_base36_codec, obfuscated_base58_codec, obfuscated_base62_codec,
    obfuscated_crockford32_codec, plain_base36_codec, plain_base58_codec, plain_base62_codec,
    plain_crockford32_codec,
};
use super::sqid::{SqidCodec, default_sqid_codec};
use super::{IdError, SnowflakeId};
use serde::de;
use serde::{Deserialize, Deserializer, Serialize, Serializer};
use std::fmt;
use std::str::FromStr;

/// 预设的 [`SnowflakeId`] 字符串编解码格式，默认选用混淆 Base36 兼具短长度与去前缀暴露。
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash, Default)]
#[non_exhaustive]
pub enum IdFormat {
    /// 原始 Base36（小写字母 + 数字，保留数值单调顺序）。
    PlainBase36,
    /// 原始 Base62（紧凑 URL 安全字符集）。
    PlainBase62,
    /// 原始 Crockford Base32（耐人工抄录，解码忽略大小写与连字符）。
    PlainCrockford32,
    /// 原始 Base58（排除 `0/O/I/l` 易混字符）。
    PlainBase58,
    /// 经默认 63-bit 混淆后的 Base36，避免相邻 ID 暴露共同前缀。
    #[default]
    ObfuscatedBase36,
    /// 经默认 63-bit 混淆后的 Base62。
    ObfuscatedBase62,
    /// 经默认 63-bit 混淆后的 Crockford Base32。
    ObfuscatedCrockford32,
    /// 经默认 63-bit 混淆后的 Base58。
    ObfuscatedBase58,
    /// 默认 Sqids 格式（含内置混淆与敏感词规避）。
    Sqid,
}

impl IdFormat {
    /// 按当前格式将 [`SnowflakeId`] 编码为字符串。
    pub fn encode_snowflake(self, id: SnowflakeId) -> Result<String, IdError> {
        match self.radix_codec() {
            Some(codec) => codec.encode_snowflake(id),
            None => default_sqid_codec().encode_snowflake(id),
        }
    }

    /// 按当前格式将编码字符串还原为 [`SnowflakeId`]。
    pub fn decode_snowflake(self, input: &str) -> Result<SnowflakeId, IdError> {
        match self.radix_codec() {
            Some(codec) => codec.decode_snowflake(input),
            None => default_sqid_codec().decode_snowflake(input),
        }
    }

    fn radix_codec(self) -> Option<&'static RadixCodec> {
        match self {
            Self::PlainBase36 => Some(plain_base36_codec()),
            Self::PlainBase62 => Some(plain_base62_codec()),
            Self::PlainCrockford32 => Some(plain_crockford32_codec()),
            Self::PlainBase58 => Some(plain_base58_codec()),
            Self::ObfuscatedBase36 => Some(obfuscated_base36_codec()),
            Self::ObfuscatedBase62 => Some(obfuscated_base62_codec()),
            Self::ObfuscatedCrockford32 => Some(obfuscated_crockford32_codec()),
            Self::ObfuscatedBase58 => Some(obfuscated_base58_codec()),
            Self::Sqid => None,
        }
    }
}

#[derive(Clone, Debug)]
enum InnerCodec {
    Radix(RadixCodec),
    Sqid(SqidCodec),
}

macro_rules! forward_codec {
    ($self:expr, $method:ident, $arg:expr) => {
        match $self {
            InnerCodec::Radix(codec) => codec.$method($arg),
            InnerCodec::Sqid(codec) => codec.$method($arg),
        }
    };
}

/// 绑定业务域前缀（如 `usr`、`ord`）的编解码器，解码时强校验前缀归属防止跨实体混用。
#[derive(Clone, Debug)]
pub struct PrefixedIdCodec {
    prefix: String,
    codec: InnerCodec,
}

impl PrefixedIdCodec {
    /// 使用默认混淆 Base36 编解码器构造带前缀编解码器。
    pub fn new(prefix: impl Into<String>) -> Result<Self, IdError> {
        Self::with_radix(prefix, obfuscated_base36_codec().clone())
    }

    /// 绑定自定义 [`RadixCodec`] 构造带前缀编解码器。
    pub fn with_radix(prefix: impl Into<String>, codec: RadixCodec) -> Result<Self, IdError> {
        Self::build(prefix, InnerCodec::Radix(codec))
    }

    /// 绑定自定义 [`SqidCodec`] 构造带前缀编解码器。
    pub fn with_sqid(prefix: impl Into<String>, codec: SqidCodec) -> Result<Self, IdError> {
        Self::build(prefix, InnerCodec::Sqid(codec))
    }

    fn build(prefix: impl Into<String>, codec: InnerCodec) -> Result<Self, IdError> {
        let prefix = prefix.into();
        super::validate_prefix(&prefix)?;
        Ok(Self { prefix, codec })
    }

    /// 返回当前编解码器绑定的业务前缀。
    pub fn prefix(&self) -> &str {
        &self.prefix
    }

    /// 将 [`SnowflakeId`] 编码为 `<prefix>_<body>` 形式。
    pub fn encode(&self, id: SnowflakeId) -> Result<String, IdError> {
        let body = forward_codec!(&self.codec, encode_snowflake, id)?;
        Ok(format!("{}_{body}", self.prefix))
    }

    /// 解码 `<prefix>_<body>` 并校验前缀匹配，不匹配时返回 [`IdError::PrefixMismatch`]。
    pub fn decode(&self, input: &str) -> Result<SnowflakeId, IdError> {
        let body = strip_expected_prefix(input, &self.prefix)?;
        forward_codec!(&self.codec, decode_snowflake, body)
    }

    /// 将任意 `u64` 编码为 `<prefix>_<body>` 形式。
    pub fn encode_u64(&self, value: u64) -> Result<String, IdError> {
        let body = forward_codec!(&self.codec, encode_u64, value)?;
        Ok(format!("{}_{body}", self.prefix))
    }

    /// 解码 `<prefix>_<body>` 为 `u64` 并校验前缀匹配。
    pub fn decode_u64(&self, input: &str) -> Result<u64, IdError> {
        let body = strip_expected_prefix(input, &self.prefix)?;
        forward_codec!(&self.codec, decode_u64, body)
    }
}

/// 携带已校验前缀与规范化字符串的 [`SnowflakeId`] 值对象，适用于 Stripe 风格 API 标识。
#[derive(Clone, Debug, PartialEq, Eq, Hash)]
pub struct PrefixedId {
    prefix: String,
    id: SnowflakeId,
    encoded: String,
}

impl PrefixedId {
    /// 使用默认 [`IdFormat::ObfuscatedBase36`] 构造带前缀 ID 值对象。
    pub fn new(prefix: impl Into<String>, id: SnowflakeId) -> Result<Self, IdError> {
        Self::with_format(prefix, id, IdFormat::ObfuscatedBase36)
    }

    /// 按指定 [`IdFormat`] 构造带前缀 ID 值对象。
    pub fn with_format(
        prefix: impl Into<String>,
        id: SnowflakeId,
        format: IdFormat,
    ) -> Result<Self, IdError> {
        let prefix = prefix.into();
        super::validate_prefix(&prefix)?;
        let encoded = format!("{prefix}_{}", format.encode_snowflake(id)?);
        Ok(Self {
            prefix,
            id,
            encoded,
        })
    }

    /// 解析带前缀字符串并核对 `expected_prefix`，适合边界层按实体类型校验入参。
    pub fn parse(input: &str, expected_prefix: &str, format: IdFormat) -> Result<Self, IdError> {
        super::validate_prefix(expected_prefix)?;
        let body = strip_expected_prefix(input, expected_prefix)?;
        Self::with_format(expected_prefix, format.decode_snowflake(body)?, format)
    }

    /// 解析任意合法前缀的带前缀字符串，校验前缀格式但不限定具体业务域。
    pub fn parse_any(input: &str, format: IdFormat) -> Result<Self, IdError> {
        let (prefix, body) = split_prefixed(input)?;
        super::validate_prefix(prefix)?;
        Self::with_format(prefix, format.decode_snowflake(body)?, format)
    }

    /// 返回前缀部分（不含 `_` 分隔符）。
    pub fn prefix(&self) -> &str {
        &self.prefix
    }

    /// 返回解码后的底层 [`SnowflakeId`]。
    pub fn id(&self) -> SnowflakeId {
        self.id
    }

    /// 返回规范化的 `<prefix>_<body>` 完整字符串切片。
    pub fn as_str(&self) -> &str {
        &self.encoded
    }
}

impl fmt::Display for PrefixedId {
    fn fmt(&self, formatter: &mut fmt::Formatter<'_>) -> fmt::Result {
        formatter.write_str(&self.encoded)
    }
}

impl AsRef<str> for PrefixedId {
    fn as_ref(&self) -> &str {
        &self.encoded
    }
}

impl FromStr for PrefixedId {
    type Err = IdError;

    fn from_str(input: &str) -> Result<Self, Self::Err> {
        Self::parse_any(input, IdFormat::ObfuscatedBase36)
    }
}

impl Serialize for PrefixedId {
    fn serialize<S: Serializer>(&self, serializer: S) -> Result<S::Ok, S::Error> {
        serializer.serialize_str(&self.encoded)
    }
}

impl<'de> Deserialize<'de> for PrefixedId {
    fn deserialize<D: Deserializer<'de>>(deserializer: D) -> Result<Self, D::Error> {
        Self::from_str(&String::deserialize(deserializer)?).map_err(de::Error::custom)
    }
}

fn split_prefixed(input: &str) -> Result<(&str, &str), IdError> {
    input
        .split_once('_')
        .ok_or_else(|| IdError::InvalidEncoding("prefixed id missing '_' separator".to_owned()))
}

fn strip_expected_prefix<'a>(input: &'a str, expected: &str) -> Result<&'a str, IdError> {
    let (actual, body) = split_prefixed(input)?;
    if actual != expected {
        let (expected, actual) = (expected.into(), actual.into());
        return Err(IdError::PrefixMismatch { expected, actual });
    }
    Ok(body)
}
