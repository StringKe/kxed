use std::borrow::Borrow;
use std::fmt::{Debug, Display, Formatter};
use std::str::FromStr;
use std::sync::Arc;

pub const MAX_GUARD_NAME_BYTES: usize = crate::audit::MAX_ACTOR_TYPE_BYTES;

/// 审计 `*_by_type` 用这些名字记录框架自身的操作者，guard 同名会让登录用户与框架操作无法区分。
pub const RESERVED_ACTOR_TYPES: [&str; 6] = [
    "system",
    "cron",
    "scheduler",
    "janitor",
    "event",
    "resident",
];

/// 一套用户体系的名字，同时写入审计 `*_by_type`，所以限定为 1..=32 bytes 的 `[a-z][a-z0-9_]*`。
#[derive(Clone, PartialEq, Eq, Hash, PartialOrd, Ord)]
pub struct GuardName(Arc<str>);

impl GuardName {
    pub fn new(name: impl Into<Arc<str>>) -> Result<Self, GuardNameError> {
        let name = name.into();
        validate_guard_name(&name)?;
        Ok(Self(name))
    }

    pub fn as_str(&self) -> &str {
        &self.0
    }

    pub(crate) fn as_arc(&self) -> &Arc<str> {
        &self.0
    }
}

/// 提取器在每个请求上检查 `Guard::NAME`，只借用不分配。
pub(crate) fn validate_guard_name(name: &str) -> Result<(), GuardNameError> {
    if !is_type_name(name) {
        return Err(GuardNameError::Invalid);
    }
    match RESERVED_ACTOR_TYPES
        .iter()
        .find(|reserved| **reserved == name)
    {
        Some(reserved) => Err(GuardNameError::Reserved(reserved)),
        None => Ok(()),
    }
}

/// guard 名与审计 actor type 写入同一列，共用一份字符集与长度规则。
pub(crate) fn is_type_name(name: &str) -> bool {
    let bytes = name.as_bytes();
    (1..=MAX_GUARD_NAME_BYTES).contains(&bytes.len())
        && bytes[0].is_ascii_lowercase()
        && bytes
            .iter()
            .all(|&byte| byte.is_ascii_lowercase() || byte.is_ascii_digit() || byte == b'_')
}

impl AsRef<str> for GuardName {
    fn as_ref(&self) -> &str {
        &self.0
    }
}

impl Borrow<str> for GuardName {
    fn borrow(&self) -> &str {
        &self.0
    }
}

impl PartialEq<str> for GuardName {
    fn eq(&self, other: &str) -> bool {
        &*self.0 == other
    }
}

impl PartialEq<&str> for GuardName {
    fn eq(&self, other: &&str) -> bool {
        &*self.0 == *other
    }
}

impl Display for GuardName {
    fn fmt(&self, formatter: &mut Formatter<'_>) -> std::fmt::Result {
        formatter.write_str(&self.0)
    }
}

impl Debug for GuardName {
    fn fmt(&self, formatter: &mut Formatter<'_>) -> std::fmt::Result {
        Debug::fmt(&*self.0, formatter)
    }
}

impl FromStr for GuardName {
    type Err = GuardNameError;

    fn from_str(name: &str) -> Result<Self, Self::Err> {
        Self::new(name)
    }
}

impl TryFrom<&str> for GuardName {
    type Error = GuardNameError;

    fn try_from(name: &str) -> Result<Self, Self::Error> {
        Self::new(name)
    }
}

impl TryFrom<String> for GuardName {
    type Error = GuardNameError;

    fn try_from(name: String) -> Result<Self, Self::Error> {
        Self::new(name)
    }
}

impl serde::Serialize for GuardName {
    fn serialize<S: serde::Serializer>(&self, serializer: S) -> Result<S::Ok, S::Error> {
        serializer.serialize_str(&self.0)
    }
}

impl<'de> serde::Deserialize<'de> for GuardName {
    fn deserialize<D: serde::Deserializer<'de>>(deserializer: D) -> Result<Self, D::Error> {
        let name = String::deserialize(deserializer)?;
        Self::new(name).map_err(crate::config::config_schema_error)
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
#[non_exhaustive]
pub enum GuardNameError {
    Invalid,
    Reserved(&'static str),
}

impl Display for GuardNameError {
    fn fmt(&self, formatter: &mut Formatter<'_>) -> std::fmt::Result {
        match self {
            Self::Invalid => write!(
                formatter,
                "guard name must be 1..={MAX_GUARD_NAME_BYTES} bytes of [a-z][a-z0-9_]*"
            ),
            Self::Reserved(name) => {
                write!(
                    formatter,
                    "guard name {name:?} is reserved for framework actors"
                )
            }
        }
    }
}

impl std::error::Error for GuardNameError {}

/// 收 guard 名的构造函数在 plugin 的 build 与 start 里直接 `?`，按配置错误报出。
impl From<GuardNameError> for crate::plugin::PluginError {
    fn from(error: GuardNameError) -> Self {
        Self::config(error)
    }
}

/// guard 名写在代码里，handler 里构造失败是接线错误。
impl From<GuardNameError> for crate::AppErr {
    #[track_caller]
    fn from(error: GuardNameError) -> Self {
        Self::internal(error.to_string())
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn guard_names_are_bounded_lowercase_identifiers_outside_reserved_actor_types() {
        for name in ["user", "admin", "a", "merchant_2", &"g".repeat(32)] {
            assert_eq!(GuardName::new(name).unwrap().as_str(), name);
        }
        for name in [
            "",
            "Admin",
            "2fa",
            "_user",
            "a-b",
            "a b",
            "用户",
            &"g".repeat(33),
        ] {
            assert_eq!(GuardName::new(name), Err(GuardNameError::Invalid), "{name}");
        }
        for name in RESERVED_ACTOR_TYPES {
            assert_eq!(GuardName::new(name), Err(GuardNameError::Reserved(name)));
        }
        let parsed: GuardName = serde_json::from_str("\"admin\"").unwrap();
        assert_eq!(parsed, "admin");
        assert!(serde_json::from_str::<GuardName>("\"system\"").is_err());
    }
}
