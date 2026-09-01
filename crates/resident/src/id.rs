//! Resident 实例的稳定标识。

use std::fmt::{Display, Formatter};
use std::sync::Arc;

/// `ResidentId` 的最大字节数，与放置 key digest 共用同一上限；超限直接拒绝
/// 而不是截断，截断会让两个不同的业务 id 落到同一个放置 key。
pub const MAX_RESIDENT_ID_BYTES: usize = 256;

/// Resident 实例的稳定标识。形状与 `kxed-task` 的 `ChildKey` 一致，但独立
/// 实现以避免 `kxed-resident` 反向依赖 `kxed-task`。
#[derive(Clone, Debug, PartialEq, Eq, Hash, PartialOrd, Ord)]
pub struct ResidentId(Arc<str>);

impl ResidentId {
    /// 校验长度并构造；空字符串与超过 [`MAX_RESIDENT_ID_BYTES`] 的字节数都会被拒绝。
    pub fn new(value: impl Into<Arc<str>>) -> Result<Self, ResidentIdError> {
        let value = value.into();
        validate(&value)?;
        Ok(Self(value))
    }

    /// 借出底层字符串切片，用于日志、放置 key digest 或与业务存储的比较。
    pub fn as_str(&self) -> &str {
        &self.0
    }
}

impl Display for ResidentId {
    fn fmt(&self, formatter: &mut Formatter<'_>) -> std::fmt::Result {
        formatter.write_str(&self.0)
    }
}

impl serde::Serialize for ResidentId {
    fn serialize<S>(&self, serializer: S) -> Result<S::Ok, S::Error>
    where
        S: serde::Serializer,
    {
        serializer.serialize_str(&self.0)
    }
}

impl<'de> serde::Deserialize<'de> for ResidentId {
    fn deserialize<D>(deserializer: D) -> Result<Self, D::Error>
    where
        D: serde::Deserializer<'de>,
    {
        let value = String::deserialize(deserializer)?;
        Self::new(value).map_err(serde::de::Error::custom)
    }
}

fn validate(value: &str) -> Result<(), ResidentIdError> {
    if value.is_empty() {
        return Err(ResidentIdError::Empty);
    }
    if value.len() > MAX_RESIDENT_ID_BYTES {
        return Err(ResidentIdError::TooLong {
            bytes: value.len(),
            limit: MAX_RESIDENT_ID_BYTES,
        });
    }
    Ok(())
}

/// [`ResidentId::new`] 的校验失败原因。
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum ResidentIdError {
    /// 空字符串不是合法标识。
    Empty,
    /// 超过 [`MAX_RESIDENT_ID_BYTES`]。
    TooLong { bytes: usize, limit: usize },
}

impl Display for ResidentIdError {
    fn fmt(&self, formatter: &mut Formatter<'_>) -> std::fmt::Result {
        match self {
            Self::Empty => formatter.write_str("resident id must not be empty"),
            Self::TooLong { bytes, limit } => {
                write!(
                    formatter,
                    "resident id is {bytes} bytes; maximum is {limit}"
                )
            }
        }
    }
}

impl std::error::Error for ResidentIdError {}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn rejects_empty_and_oversized_ids() {
        assert_eq!(ResidentId::new(""), Err(ResidentIdError::Empty));
        assert!(ResidentId::new("room-1").is_ok());
        assert!(ResidentId::new("x".repeat(MAX_RESIDENT_ID_BYTES + 1)).is_err());
    }

    #[test]
    fn round_trips_through_serde_json() {
        let id = ResidentId::new("room-1").expect("valid id");
        let json = serde_json::to_string(&id).expect("serialize");
        let parsed: ResidentId = serde_json::from_str(&json).expect("deserialize");
        assert_eq!(id, parsed);
        assert!(serde_json::from_str::<ResidentId>("\"\"").is_err());
    }
}
