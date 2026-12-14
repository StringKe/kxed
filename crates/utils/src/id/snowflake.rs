use super::prefixed::{IdFormat, PrefixedId};
use super::IdError;
use serde::de::{self, Visitor};
use serde::{Deserialize, Deserializer, Serialize, Serializer};
use std::fmt;
use std::str::FromStr;

/// 默认纪元：`2025-01-01T00:00:00Z`（Unix 毫秒），41 位时间戳可覆盖约 69.7 年（至 2094 年）。
pub const DEFAULT_EPOCH_MS: u64 = 1_735_689_600_000;

/// 时间戳偏移位宽（41 bits）。
pub const TIMESTAMP_BITS: u32 = 41;
/// 节点编号位宽（10 bits，`0..=1023`）。
pub const NODE_ID_BITS: u32 = 10;
/// 同毫秒内自增序列号位宽（12 bits，`0..=4095`）。
pub const SEQUENCE_BITS: u32 = 12;

/// 41 位时间戳偏移最大值（`2^41 - 1` 毫秒，约 69.7 年）。
pub const MAX_TIMESTAMP_OFFSET_MS: u64 = (1_u64 << TIMESTAMP_BITS) - 1;
/// 10 位节点编号最大值（`1023`）。
pub const MAX_NODE_ID: u16 = ((1_u32 << NODE_ID_BITS) - 1) as u16;
/// 12 位毫秒内序列号最大值（`4095`）。
pub const MAX_SEQUENCE: u16 = ((1_u32 << SEQUENCE_BITS) - 1) as u16;

pub(crate) const TIMESTAMP_SHIFT: u32 = NODE_ID_BITS + SEQUENCE_BITS;
pub(crate) const NODE_ID_SHIFT: u32 = SEQUENCE_BITS;
const LOWER_BITS_MASK: u64 = (1_u64 << TIMESTAMP_SHIFT) - 1;

/// 63 位非负时间有序数字 ID（`i64`，最高符号位恒为 `0`）。
#[derive(Clone, Copy, Debug, PartialEq, Eq, PartialOrd, Ord, Hash)]
#[repr(transparent)]
pub struct SnowflakeId(i64);

impl SnowflakeId {
    /// 从原始 `i64` 构造；拒绝负值，确保最高符号位恒为 `0`。
    pub fn from_i64(raw: i64) -> Result<Self, IdError> {
        if raw < 0 {
            return Err(IdError::InvalidSnowflakeId(format!(
                "snowflake id must be non-negative, got {raw}"
            )));
        }
        Ok(Self(raw))
    }

    /// 按各段位值拼装 `SnowflakeId`（`timestamp_offset_ms` 为相对纪元的毫秒偏移）。
    pub fn from_parts(
        timestamp_offset_ms: u64,
        node_id: u16,
        sequence: u16,
    ) -> Result<Self, IdError> {
        if timestamp_offset_ms > MAX_TIMESTAMP_OFFSET_MS {
            return Err(IdError::TimestampOutOfRange {
                timestamp_ms: timestamp_offset_ms,
                epoch_ms: 0,
                max_offset_ms: MAX_TIMESTAMP_OFFSET_MS,
            });
        }
        if node_id > MAX_NODE_ID {
            return Err(IdError::InvalidNodeId {
                node_id,
                max: MAX_NODE_ID,
            });
        }
        if sequence > MAX_SEQUENCE {
            return Err(IdError::InvalidSnowflakeId(format!(
                "sequence {sequence} exceeds max {MAX_SEQUENCE}"
            )));
        }
        Ok(Self::from_parts_unchecked(
            timestamp_offset_ms,
            node_id,
            sequence,
        ))
    }

    pub(crate) const fn from_parts_unchecked(
        timestamp_offset_ms: u64,
        node_id: u16,
        sequence: u16,
    ) -> Self {
        let bits = (timestamp_offset_ms << TIMESTAMP_SHIFT)
            | ((node_id as u64) << NODE_ID_SHIFT)
            | (sequence as u64);
        Self(bits as i64)
    }

    /// 返回底层 `i64` 数值（恒 `>= 0`）。
    pub const fn as_i64(self) -> i64 {
        self.0
    }

    /// 返回底层无符号 `u64` 数值。
    pub const fn as_u64(self) -> u64 {
        self.0 as u64
    }

    /// 提取 41 位相对纪元毫秒偏移。
    pub const fn timestamp_ms(self) -> u64 {
        (self.0 as u64) >> TIMESTAMP_SHIFT
    }

    /// 提取 10 位节点编号（`0..=1023`）。
    pub const fn node_id(self) -> u16 {
        (((self.0 as u64) >> NODE_ID_SHIFT) & (MAX_NODE_ID as u64)) as u16
    }

    /// 提取 12 位毫秒内序列号（`0..=4095`）。
    pub const fn sequence(self) -> u16 {
        ((self.0 as u64) & (MAX_SEQUENCE as u64)) as u16
    }

    /// 按默认纪元（[`DEFAULT_EPOCH_MS`]）还原生成时刻的 Unix 毫秒时间戳。
    pub const fn created_at_unix_ms(self) -> u64 {
        self.created_at_unix_ms_with_epoch(DEFAULT_EPOCH_MS)
    }

    /// 按指定纪元还原生成时刻的 Unix 毫秒时间戳。
    pub const fn created_at_unix_ms_with_epoch(self, epoch_ms: u64) -> u64 {
        epoch_ms.saturating_add(self.timestamp_ms())
    }

    /// 构造默认纪元下指定 Unix 毫秒时刻的最小可能 ID（`node_id = 0, sequence = 0`），
    /// 可与 [`Self::max_for_timestamp_ms`] 组合执行 `WHERE id BETWEEN min AND max` 主键时间区间扫描。
    pub fn min_for_timestamp_ms(unix_ms: u64) -> Result<Self, IdError> {
        Self::min_for_timestamp_ms_with_epoch(unix_ms, DEFAULT_EPOCH_MS)
    }

    /// 构造默认纪元下指定 Unix 毫秒时刻的最大可能 ID（`node_id = 1023, sequence = 4095`）。
    pub fn max_for_timestamp_ms(unix_ms: u64) -> Result<Self, IdError> {
        Self::max_for_timestamp_ms_with_epoch(unix_ms, DEFAULT_EPOCH_MS)
    }

    /// 构造自定义纪元下指定 Unix 毫秒时刻的最小可能 ID。
    pub fn min_for_timestamp_ms_with_epoch(unix_ms: u64, epoch_ms: u64) -> Result<Self, IdError> {
        let offset = offset_for_unix_ms(unix_ms, epoch_ms)?;
        Ok(Self((offset << TIMESTAMP_SHIFT) as i64))
    }

    /// 构造自定义纪元下指定 Unix 毫秒时刻的最大可能 ID。
    pub fn max_for_timestamp_ms_with_epoch(unix_ms: u64, epoch_ms: u64) -> Result<Self, IdError> {
        let offset = offset_for_unix_ms(unix_ms, epoch_ms)?;
        Ok(Self(((offset << TIMESTAMP_SHIFT) | LOWER_BITS_MASK) as i64))
    }

    /// 输出 19 位前导补零的十进制字符串，使文本列字节字典序与 64 位数值时间序完全一致。
    pub fn to_sortable_string(self) -> String {
        format!("{:019}", self.0)
    }

    /// 编码为紧凑 `Sqid` 字符串（默认带 63 位混淆，隐藏时序递增特征）。
    pub fn to_sqid(self) -> Result<String, IdError> {
        super::sqid::default_sqid_codec().encode_snowflake(self)
    }

    /// 从 `Sqid` 字符串解码还原 [`SnowflakeId`]。
    pub fn from_sqid(input: &str) -> Result<Self, IdError> {
        super::sqid::default_sqid_codec().decode_snowflake(input)
    }

    /// 编码为 `<prefix>_<obfuscated_base36>` 业务前缀标识。
    pub fn to_prefixed(self, prefix: &str) -> Result<String, IdError> {
        let prefixed = PrefixedId::with_format(prefix, self, IdFormat::ObfuscatedBase36)?;
        Ok(prefixed.as_str().to_owned())
    }

    /// 解析带预期前缀的业务标识并校验前缀匹配。
    pub fn from_prefixed(input: &str, expected_prefix: &str) -> Result<Self, IdError> {
        PrefixedId::parse(input, expected_prefix, IdFormat::ObfuscatedBase36)
            .map(|prefixed| prefixed.id())
    }
}

macro_rules! impl_snowflake_radix_methods {
    ($(($enc:ident, $dec:ident, $codec:ident, $enc_doc:literal, $dec_doc:literal);)+) => {
        impl SnowflakeId {
            $(
                #[doc = $enc_doc]
                pub fn $enc(self) -> String {
                    super::radix::$codec()
                        .encode_snowflake(self)
                        .expect("builtin snowflake radix encoding is infallible")
                }

                #[doc = $dec_doc]
                pub fn $dec(input: &str) -> Result<Self, IdError> {
                    super::radix::$codec().decode_snowflake(input)
                }
            )+
        }
    };
}

impl_snowflake_radix_methods! {
    (to_base36, from_base36, plain_base36_codec, "编码为明文 `Base36` 字符串。", "从明文 `Base36` 字符串解码。");
    (to_base62, from_base62, plain_base62_codec, "编码为明文 `Base62` 字符串。", "从明文 `Base62` 字符串解码。");
    (to_crockford32, from_crockford32, plain_crockford32_codec, "编码为明文 `Crockford Base32` 字符串。", "从明文 `Crockford Base32` 字符串解码（容忍大小写与 `I/L/O/-`）。");
    (to_base58, from_base58, plain_base58_codec, "编码为明文 `Base58` 字符串。", "从明文 `Base58` 字符串解码。");
    (to_obfuscated_base36, from_obfuscated_base36, obfuscated_base36_codec, "编码为混淆 `Base36` 字符串，消除连续 ID 的公共前缀。", "从混淆 `Base36` 字符串解码。");
    (to_obfuscated_base62, from_obfuscated_base62, obfuscated_base62_codec, "编码为混淆 `Base62` 字符串，消除连续 ID 的公共前缀。", "从混淆 `Base62` 字符串解码。");
    (to_obfuscated_crockford32, from_obfuscated_crockford32, obfuscated_crockford32_codec, "编码为混淆 `Crockford Base32` 字符串。", "从混淆 `Crockford Base32` 字符串解码。");
    (to_obfuscated_base58, from_obfuscated_base58, obfuscated_base58_codec, "编码为混淆 `Base58` 字符串。", "从混淆 `Base58` 字符串解码。");
}

fn offset_for_unix_ms(unix_ms: u64, epoch_ms: u64) -> Result<u64, IdError> {
    let Some(offset) = unix_ms.checked_sub(epoch_ms) else {
        return Err(IdError::TimestampOutOfRange {
            timestamp_ms: unix_ms,
            epoch_ms,
            max_offset_ms: MAX_TIMESTAMP_OFFSET_MS,
        });
    };
    if offset > MAX_TIMESTAMP_OFFSET_MS {
        return Err(IdError::TimestampOutOfRange {
            timestamp_ms: unix_ms,
            epoch_ms,
            max_offset_ms: MAX_TIMESTAMP_OFFSET_MS,
        });
    }
    Ok(offset)
}

impl fmt::Display for SnowflakeId {
    fn fmt(&self, formatter: &mut fmt::Formatter<'_>) -> fmt::Result {
        write!(formatter, "{}", self.0)
    }
}

impl FromStr for SnowflakeId {
    type Err = IdError;

    fn from_str(input: &str) -> Result<Self, Self::Err> {
        if input.is_empty() || !input.bytes().all(|byte| byte.is_ascii_digit()) {
            return Err(IdError::InvalidSnowflakeId(format!(
                "expected unsigned decimal digits, got {input:?}"
            )));
        }
        let parsed = input
            .parse::<i64>()
            .map_err(|error| IdError::InvalidSnowflakeId(format!("{input:?}: {error}")))?;
        Self::from_i64(parsed)
    }
}

impl From<SnowflakeId> for i64 {
    fn from(id: SnowflakeId) -> Self {
        id.0
    }
}

impl TryFrom<i64> for SnowflakeId {
    type Error = IdError;

    fn try_from(value: i64) -> Result<Self, Self::Error> {
        Self::from_i64(value)
    }
}

impl Serialize for SnowflakeId {
    fn serialize<S: Serializer>(&self, serializer: S) -> Result<S::Ok, S::Error> {
        serializer.serialize_i64(self.0)
    }
}

impl<'de> Deserialize<'de> for SnowflakeId {
    fn deserialize<D: Deserializer<'de>>(deserializer: D) -> Result<Self, D::Error> {
        deserializer.deserialize_any(SnowflakeVisitor)
    }
}

struct SnowflakeVisitor;

impl Visitor<'_> for SnowflakeVisitor {
    type Value = SnowflakeId;

    fn expecting(&self, formatter: &mut fmt::Formatter<'_>) -> fmt::Result {
        formatter.write_str("a non-negative 64-bit snowflake id as integer or decimal string")
    }

    fn visit_i64<E: de::Error>(self, value: i64) -> Result<Self::Value, E> {
        SnowflakeId::from_i64(value).map_err(E::custom)
    }

    fn visit_u64<E: de::Error>(self, value: u64) -> Result<Self::Value, E> {
        let raw = i64::try_from(value).map_err(E::custom)?;
        SnowflakeId::from_i64(raw).map_err(E::custom)
    }

    fn visit_str<E: de::Error>(self, value: &str) -> Result<Self::Value, E> {
        value.parse::<SnowflakeId>().map_err(E::custom)
    }
}
