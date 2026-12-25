//! 64 位时间有序数字 ID（[`SnowflakeId`]，默认零依赖可用）。
//! 位布局：`1 bit 符号位(0) | 41 bits 毫秒时间戳偏移（自 2025-01-01T00:00:00Z）| 10 bits 节点 ID | 12 bits 毫秒内序列号`。

mod generator;
mod global;
mod obfuscate;
mod prefixed;
mod radix;
mod serde_codec;
mod serde_fmt;
mod short_code;
mod snowflake;
mod sqid;

use std::fmt;

pub use generator::{DEFAULT_MAX_BACKWARD_DRIFT_MS, SnowflakeConfig, SnowflakeGenerator};
pub use global::{global_generator, init_node_id, next_id, next_id_i64};
pub use obfuscate::{
    DEFAULT_OBFUSCATOR_BITS, IdObfuscator, MAX_OBFUSCATOR_BITS, MIN_OBFUSCATOR_BITS,
};
pub use prefixed::{IdFormat, PrefixedId, PrefixedIdCodec};
pub use radix::{IdAlphabet, RadixCodec};
pub use serde_codec::{
    serde_base36, serde_base62, serde_crockford32, serde_obfuscated_base36,
    serde_obfuscated_base62, serde_opt_base36, serde_opt_base62, serde_opt_crockford32,
    serde_opt_obfuscated_base36, serde_opt_obfuscated_base62, serde_opt_sqid, serde_sqid,
};
pub use serde_fmt::{SnowflakeSerdeTarget, serde_opt_string, serde_string};
pub use short_code::{
    DEFAULT_SHORT_CODE_LEN, MAX_SHORT_CODE_LEN, MIN_SHORT_CODE_LEN, ShortCodeGenerator,
    ShortCodeOptions, random_short_code, random_short_code_with,
};
pub use snowflake::{
    DEFAULT_EPOCH_MS, MAX_NODE_ID, MAX_SEQUENCE, MAX_TIMESTAMP_OFFSET_MS, NODE_ID_BITS,
    SEQUENCE_BITS, SnowflakeId, TIMESTAMP_BITS,
};
pub use sqid::{SqidCodec, SqidOptions};

/// 标识生成、解析或规范化失败错误。
#[derive(Clone, Debug, PartialEq, Eq)]
#[non_exhaustive]
pub enum IdError {
    /// 系统时钟发生超过允许阈值的回拨。
    ClockMovedBackwards {
        /// 此前观察到的最大毫秒时间戳（Unix 毫秒）。
        last_ms: u64,
        /// 当前读取到的系统毫秒时间戳（Unix 毫秒）。
        now_ms: u64,
        /// 实际回拨幅度（毫秒）。
        drift_ms: u64,
    },
    /// 节点编号超出 `0..=1023` 范围。
    InvalidNodeId {
        /// 传入的非法节点编号。
        node_id: u16,
        /// 允许的最大节点编号（1023）。
        max: u16,
    },
    /// 时间戳早于自定义纪元或超出 41 位毫秒偏移上限（约 69.7 年）。
    TimestampOutOfRange {
        /// 传入或读取到的 Unix 毫秒时间戳。
        timestamp_ms: u64,
        /// 生成器使用的纪元毫秒时间戳。
        epoch_ms: u64,
        /// 允许的最大毫秒偏移。
        max_offset_ms: u64,
    },
    /// 非法的 Snowflake ID（例如负数、非十进制数字或溢出）。
    InvalidSnowflakeId(String),
    /// 全局默认生成器已按另一个节点编号初始化。
    NodeIdAlreadyInitialized {
        /// 已生效的节点编号。
        existing: u16,
        /// 本次尝试设置的节点编号。
        requested: u16,
    },
    /// 字符表不符合最小长度、单字节 ASCII 或无重复约束。
    InvalidAlphabet(String),
    /// 编码文本为空、超长、含非法字符或未通过规范化校验。
    InvalidEncoding(String),
    /// 混淆器位宽超出允许范围。
    InvalidBitWidth {
        /// 传入的位宽。
        bits: u8,
        /// 允许的最小位宽。
        min: u8,
        /// 允许的最大位宽。
        max: u8,
    },
    /// 数值超出当前位宽可表达上限。
    ValueOutOfRange {
        /// 传入的数值。
        value: u64,
        /// 当前配置允许的最大值。
        max: u64,
    },
    /// 短码或编码结果长度超出允许范围。
    InvalidLength {
        /// 实际或请求的长度。
        length: usize,
        /// 允许的最小长度。
        min: usize,
        /// 允许的最大长度。
        max: usize,
    },
    /// ID 前缀不符合 `1..=32` 字节 `[a-z][a-z0-9]*` 约定。
    InvalidPrefix(String),
    /// 带前缀 ID 的实际前缀与预期不符。
    PrefixMismatch {
        /// 调用方预期的前缀。
        expected: String,
        /// 输入文本中解析出的实际前缀。
        actual: String,
    },
    /// Sqids 编码或解码操作失败。
    SqidFailed(String),
    /// 系统密码学随机数源不可用。
    RandomUnavailable(String),
}

impl fmt::Display for IdError {
    fn fmt(&self, formatter: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            Self::ClockMovedBackwards {
                last_ms,
                now_ms,
                drift_ms,
            } => write!(
                formatter,
                "system clock moved backwards by {drift_ms}ms (last={last_ms}, now={now_ms})"
            ),
            Self::InvalidNodeId { node_id, max } => {
                write!(formatter, "snowflake node_id {node_id} exceeds max {max}")
            }
            Self::TimestampOutOfRange {
                timestamp_ms,
                epoch_ms,
                max_offset_ms,
            } => write!(
                formatter,
                "timestamp {timestamp_ms}ms is out of range for epoch {epoch_ms}ms (max offset {max_offset_ms}ms)"
            ),
            Self::InvalidSnowflakeId(reason) => {
                write!(formatter, "invalid snowflake id: {reason}")
            }
            Self::NodeIdAlreadyInitialized {
                existing,
                requested,
            } => write!(
                formatter,
                "global snowflake node_id already initialized to {existing}, cannot re-initialize to {requested}"
            ),
            Self::InvalidAlphabet(reason) => write!(formatter, "invalid id alphabet: {reason}"),
            Self::InvalidEncoding(reason) => write!(formatter, "invalid encoded id: {reason}"),
            Self::InvalidBitWidth { bits, min, max } => write!(
                formatter,
                "obfuscator bit width {bits} is out of range ({min}..={max})"
            ),
            Self::ValueOutOfRange { value, max } => {
                write!(formatter, "id value {value} exceeds max {max}")
            }
            Self::InvalidLength { length, min, max } => {
                write!(
                    formatter,
                    "id length {length} is out of range ({min}..={max})"
                )
            }
            Self::InvalidPrefix(reason) => write!(formatter, "invalid id prefix: {reason}"),
            Self::PrefixMismatch { expected, actual } => write!(
                formatter,
                "id prefix mismatch: expected {expected:?}, got {actual:?}"
            ),
            Self::SqidFailed(reason) => write!(formatter, "sqid operation failed: {reason}"),
            Self::RandomUnavailable(reason) => {
                write!(formatter, "cryptographic randomness unavailable: {reason}")
            }
        }
    }
}

impl std::error::Error for IdError {}

/// 统一前缀格式约束，避免调用方拼接出含分隔符或大小写混杂的歧义 ID。
pub(crate) fn validate_prefix(prefix: &str) -> Result<(), IdError> {
    let bytes = prefix.as_bytes();
    if bytes.is_empty() || bytes.len() > 32 {
        return Err(IdError::InvalidPrefix(format!(
            "prefix length must be 1..=32, got {}",
            bytes.len()
        )));
    }
    if !bytes[0].is_ascii_lowercase()
        || !bytes[1..]
            .iter()
            .all(|byte| byte.is_ascii_lowercase() || byte.is_ascii_digit())
    {
        return Err(IdError::InvalidPrefix(format!(
            "prefix must start with lowercase ASCII letter and contain only a-z0-9, got {prefix:?}"
        )));
    }
    Ok(())
}
