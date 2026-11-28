use super::{TaskOptionsError, MAX_IDEMPOTENCY_KEY_BYTES};
use std::fmt::{Display, Formatter};
use std::sync::Arc;

/// 任务提交幂等键（非空且长度不超过 `MAX_IDEMPOTENCY_KEY_BYTES`），同键重复提交返回首次接纳的任务句柄。
#[derive(Clone, Debug, PartialEq, Eq, Hash)]
pub struct IdempotencyKey(Arc<str>);

impl IdempotencyKey {
    pub fn new(value: impl Into<Arc<str>>) -> Result<Self, TaskOptionsError> {
        let value = value.into();
        if value.is_empty() {
            return Err(TaskOptionsError::EmptyIdempotencyKey);
        }
        if value.len() > MAX_IDEMPOTENCY_KEY_BYTES {
            return Err(TaskOptionsError::IdempotencyKeyTooLong);
        }
        Ok(Self(value))
    }

    pub fn as_str(&self) -> &str {
        &self.0
    }
}

impl serde::Serialize for IdempotencyKey {
    fn serialize<S>(&self, serializer: S) -> Result<S::Ok, S::Error>
    where
        S: serde::Serializer,
    {
        serializer.serialize_str(&self.0)
    }
}

impl<'de> serde::Deserialize<'de> for IdempotencyKey {
    fn deserialize<D>(deserializer: D) -> Result<Self, D::Error>
    where
        D: serde::Deserializer<'de>,
    {
        let value = <String as serde::Deserialize>::deserialize(deserializer)?;
        Self::new(value).map_err(serde::de::Error::custom)
    }
}

impl Display for IdempotencyKey {
    fn fmt(&self, formatter: &mut Formatter<'_>) -> std::fmt::Result {
        formatter.write_str(&self.0)
    }
}
