mod affinity;
mod key;
mod kind;
pub(crate) mod text_serde;

pub use affinity::{
    TaskAffinity, AFFINITY_ENVELOPE_OVERHEAD, MAX_AFFINITY_KEY_BYTES, MAX_AFFINITY_NAMESPACE_BYTES,
};
pub use key::{ChildKey, TaskKeyError, MAX_TASK_KEY_BYTES};
pub use kind::key_of;
pub(crate) use kind::RESERVED_TASK_KEY_MAX;

use std::fmt::{Display, Formatter};
use std::str::FromStr;

/// JSON、`Path` 与 `Query` 里是与 `Display` 相同的 32 位十六进制文本，可以直接放进请求与响应。
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash, PartialOrd, Ord)]
pub struct TaskId([u8; 16]);

#[derive(serde::Serialize, serde::Deserialize)]
#[serde(rename = "TaskId")]
struct RawTaskId([u8; 16]);

impl From<TaskId> for RawTaskId {
    fn from(id: TaskId) -> Self {
        Self(id.0)
    }
}

impl From<RawTaskId> for TaskId {
    fn from(raw: RawTaskId) -> Self {
        Self(raw.0)
    }
}

text_serde::readable_as_text!(TaskId, RawTaskId);

impl TaskId {
    pub const fn from_bytes(bytes: [u8; 16]) -> Self {
        Self(bytes)
    }

    pub const fn as_bytes(&self) -> &[u8; 16] {
        &self.0
    }
}

impl Display for TaskId {
    fn fmt(&self, formatter: &mut Formatter<'_>) -> std::fmt::Result {
        formatter.write_str(&const_hex::encode(self.0))
    }
}

impl FromStr for TaskId {
    type Err = ParseTaskIdError;

    /// `const_hex` 会剥掉 `0x` 前缀，长度前置校验把它挡在外面：id 的文本形式
    /// 只有裸 32 位十六进制一种。
    fn from_str(value: &str) -> Result<Self, Self::Err> {
        (value.len() == 32)
            .then(|| const_hex::decode_to_array(value).ok())
            .flatten()
            .map(Self)
            .ok_or(ParseTaskIdError)
    }
}

#[non_exhaustive]
#[derive(Clone, Copy, Debug, PartialEq, Eq, thiserror::Error)]
#[error("TaskId must be exactly 32 hexadecimal ASCII characters")]
pub struct ParseTaskIdError;

#[cfg(test)]
mod tests;
