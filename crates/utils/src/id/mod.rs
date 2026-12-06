//! 64 位时间有序数字 ID（[`SnowflakeId`]，默认零依赖可用）与传统兼容标识工具（`id` feature）。
//! 位布局：`1 bit 符号位(0) | 41 bits 毫秒时间戳偏移（自 2025-01-01T00:00:00Z）| 10 bits 节点 ID | 12 bits 毫秒内序列号`。

#[cfg(feature = "id")]
mod extra;
mod generator;
mod global;
mod serde_fmt;
mod snowflake;

use std::fmt;

#[cfg(feature = "id")]
#[cfg_attr(docsrs, doc(cfg(feature = "id")))]
pub use extra::{
    canonical_json_blake3, canonical_json_string, canonical_json_u64, new_ulid, new_uuid_v7,
    new_uuid_v7_bytes, random_short_id, random_short_id_with_alphabet, DEFAULT_SHORT_ID_ALPHABET,
};
pub use generator::{DEFAULT_MAX_BACKWARD_DRIFT_MS, SnowflakeConfig, SnowflakeGenerator};
pub use global::{global_generator, init_node_id, next_id, next_id_i64};
pub use serde_fmt::{serde_opt_string, serde_string, SnowflakeSerdeTarget};
pub use snowflake::{
    SnowflakeId, DEFAULT_EPOCH_MS, MAX_NODE_ID, MAX_SEQUENCE, MAX_TIMESTAMP_OFFSET_MS,
    NODE_ID_BITS, SEQUENCE_BITS, TIMESTAMP_BITS,
};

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
    /// 操作系统安全随机源不可用。
    RandomUnavailable(String),
    /// 自定义字符集为空、包含非 ASCII 字符或超过 255 字节。
    InvalidAlphabet(String),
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
            Self::RandomUnavailable(reason) => {
                write!(formatter, "system csprng unavailable: {reason}")
            }
            Self::InvalidAlphabet(reason) => {
                write!(formatter, "invalid short id alphabet: {reason}")
            }
        }
    }
}

impl std::error::Error for IdError {}
