//! Resident 实体实例的稳定业务标识。

use std::fmt::{Display, Formatter};
use std::sync::Arc;

/// [`ResidentId`] 允许的最大 UTF-8 字节长度；超出上限直接拒绝以避免截断引发哈希碰撞。
pub const MAX_RESIDENT_ID_BYTES: usize = 256;

/// Resident 实例的非空有界字符串标识，内部以引用计数切片共享。
#[derive(Clone, Debug, PartialEq, Eq, Hash, PartialOrd, Ord)]
pub struct ResidentId(Arc<str>);

impl ResidentId {
    /// 校验非空且字节长度不超过 [`MAX_RESIDENT_ID_BYTES`] 后构造实例标识。
    pub fn new(value: impl Into<Arc<str>>) -> Result<Self, ResidentIdError> {
        let value = value.into();
        validate(&value)?;
        Ok(Self(value))
    }

    /// 返回底层字符串切片。
    pub fn as_str(&self) -> &str {
        &self.0
    }

    /// 结合 `R::NAME` 派生 128 位放置摘要，供路由、查找、退避与归属查询统一使用。
    pub(crate) fn digest<R: crate::resident::Resident>(&self) -> [u8; 16] {
        crate::resident::table::ResidentTable::digest_of(R::NAME, self.as_str())
    }
}

impl From<ResidentId> for String {
    fn from(id: ResidentId) -> Self {
        id.0.as_ref().to_owned()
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

/// [`ResidentId::new`] 的标识校验错误。
#[derive(Clone, Copy, Debug, PartialEq, Eq, thiserror::Error)]
#[non_exhaustive]
pub enum ResidentIdError {
    /// 传入了空字符串。
    #[error("resident id must not be empty")]
    Empty,
    /// 字节长度超出 [`MAX_RESIDENT_ID_BYTES`]。
    #[error("resident id is {bytes} bytes; maximum is {limit}")]
    TooLong { bytes: usize, limit: usize },
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn round_trips_through_serde_json() {
        let id = ResidentId::new("room-1").expect("valid id");
        let json = serde_json::to_string(&id).expect("serialize");
        let parsed: ResidentId = serde_json::from_str(&json).expect("deserialize");
        assert_eq!(id, parsed);
        assert!(serde_json::from_str::<ResidentId>("\"\"").is_err());
    }
}
