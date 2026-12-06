use super::SnowflakeId;
use serde::de::{self, Visitor};
use serde::{Deserializer, Serializer};
use std::fmt;

/// 可配合 [`serde_string`] / [`serde_opt_string`] 进行字符串防精度丢失编解码的 64 位 ID 类型。
pub trait SnowflakeSerdeTarget: Sized {
    /// 转为底层 `i64` 数值用于十进制字符串输出。
    fn to_i64_raw(&self) -> i64;
    /// 从底层 `i64` 还原目标类型。
    fn from_i64_raw(value: i64) -> Result<Self, String>;
}

impl SnowflakeSerdeTarget for SnowflakeId {
    fn to_i64_raw(&self) -> i64 {
        self.as_i64()
    }

    fn from_i64_raw(value: i64) -> Result<Self, String> {
        SnowflakeId::from_i64(value).map_err(|error| error.to_string())
    }
}

impl SnowflakeSerdeTarget for i64 {
    fn to_i64_raw(&self) -> i64 {
        *self
    }

    fn from_i64_raw(value: i64) -> Result<Self, String> {
        Ok(value)
    }
}

/// 防止 JavaScript `Number` 53 位精度丢失的 `serde` 编解码模块：
/// 序列化输出十进制字符串，反序列化同时兼容 JSON 字符串与数字。
pub mod serde_string {
    use super::*;

    /// 将 64 位 ID 序列化为十进制字符串。
    pub fn serialize<T, S>(value: &T, serializer: S) -> Result<S::Ok, S::Error>
    where
        T: SnowflakeSerdeTarget,
        S: Serializer,
    {
        serializer.serialize_str(&value.to_i64_raw().to_string())
    }

    /// 从 JSON 字符串或数字反序列化 64 位 ID。
    pub fn deserialize<'de, T, D>(deserializer: D) -> Result<T, D::Error>
    where
        T: SnowflakeSerdeTarget,
        D: Deserializer<'de>,
    {
        deserializer.deserialize_any(StringOrIntVisitor::<T>(std::marker::PhantomData))
    }
}

/// 适用于 `Option<SnowflakeId>` 与 `Option<i64>` 的防 JS 精度丢失 `serde` 模块。
pub mod serde_opt_string {
    use super::*;

    /// `Some(id)` 序列化为十进制字符串，`None` 序列化为 `null`。
    pub fn serialize<T, S>(value: &Option<T>, serializer: S) -> Result<S::Ok, S::Error>
    where
        T: SnowflakeSerdeTarget,
        S: Serializer,
    {
        match value {
            Some(inner) => serializer.serialize_some(&inner.to_i64_raw().to_string()),
            None => serializer.serialize_none(),
        }
    }

    /// 兼容 `null`、JSON 字符串与数字反序列化为 `Option<T>`。
    pub fn deserialize<'de, T, D>(deserializer: D) -> Result<Option<T>, D::Error>
    where
        T: SnowflakeSerdeTarget,
        D: Deserializer<'de>,
    {
        deserializer.deserialize_option(OptStringOrIntVisitor::<T>(std::marker::PhantomData))
    }
}

struct StringOrIntVisitor<T>(std::marker::PhantomData<T>);

impl<T: SnowflakeSerdeTarget> Visitor<'_> for StringOrIntVisitor<T> {
    type Value = T;

    fn expecting(&self, formatter: &mut fmt::Formatter<'_>) -> fmt::Result {
        formatter.write_str("a 64-bit integer or decimal string")
    }

    fn visit_i64<E: de::Error>(self, value: i64) -> Result<Self::Value, E> {
        T::from_i64_raw(value).map_err(E::custom)
    }

    fn visit_u64<E: de::Error>(self, value: u64) -> Result<Self::Value, E> {
        let raw = i64::try_from(value).map_err(E::custom)?;
        T::from_i64_raw(raw).map_err(E::custom)
    }

    fn visit_str<E: de::Error>(self, value: &str) -> Result<Self::Value, E> {
        let raw = value.parse::<i64>().map_err(E::custom)?;
        T::from_i64_raw(raw).map_err(E::custom)
    }
}

struct OptStringOrIntVisitor<T>(std::marker::PhantomData<T>);

impl<'de, T: SnowflakeSerdeTarget> Visitor<'de> for OptStringOrIntVisitor<T> {
    type Value = Option<T>;

    fn expecting(&self, formatter: &mut fmt::Formatter<'_>) -> fmt::Result {
        formatter.write_str("null, a 64-bit integer, or a decimal string")
    }

    fn visit_none<E: de::Error>(self) -> Result<Self::Value, E> {
        Ok(None)
    }

    fn visit_unit<E: de::Error>(self) -> Result<Self::Value, E> {
        Ok(None)
    }

    fn visit_some<D: Deserializer<'de>>(self, deserializer: D) -> Result<Self::Value, D::Error> {
        serde_string::deserialize(deserializer).map(Some)
    }
}
