mod affinity;
mod key;
mod kind;

pub use affinity::{
    TaskAffinity, AFFINITY_ENVELOPE_OVERHEAD, MAX_AFFINITY_KEY_BYTES, MAX_AFFINITY_NAMESPACE_BYTES,
};
pub use key::{ChildKey, TaskKeyError, MAX_TASK_KEY_BYTES};
pub use kind::kind_of;
pub(crate) use kind::RESERVED_TASK_KIND_MAX;

use std::fmt::{Display, Formatter};
use std::str::FromStr;

#[derive(
    Clone, Copy, Debug, PartialEq, Eq, Hash, PartialOrd, Ord, serde::Serialize, serde::Deserialize,
)]
pub struct TaskId([u8; 16]);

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

#[derive(Clone, Copy, Debug, PartialEq, Eq, thiserror::Error)]
#[error("TaskId must be exactly 32 hexadecimal ASCII characters")]
pub struct ParseTaskIdError;

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn task_id_round_trips_without_exposing_runtime_identity() {
        let id = TaskId::from_bytes([0x5a; 16]);
        let rendered = id.to_string();
        assert_eq!(rendered.len(), 32);
        assert_eq!(rendered.parse(), Ok(id));
        assert!("5a".parse::<TaskId>().is_err());
        assert!("zzzzzzzzzzzzzzzzzzzzzzzzzzzzzzzz"
            .parse::<TaskId>()
            .is_err());
    }
}
