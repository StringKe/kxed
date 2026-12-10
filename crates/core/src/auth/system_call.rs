use super::{AuthzError, PrincipalUid};
use serde::{Deserialize, Serialize};
use std::sync::Arc;

pub const MAX_SYSTEM_CALL_NAME_BYTES: usize = 128;
pub const MAX_SYSTEM_CALL_REASON_BYTES: usize = 256;

/// 系统内部后台任务的具名逃生口，映射到 `System::<name>` 参与 Cedar 策略评估并强制审计。
#[derive(Clone, Debug, PartialEq, Eq, Hash)]
pub struct SystemCall {
    name: Arc<str>,
    reason: Arc<str>,
}

impl Serialize for SystemCall {
    fn serialize<S: serde::Serializer>(&self, serializer: S) -> Result<S::Ok, S::Error> {
        #[derive(Serialize)]
        struct Wire<'a> {
            name: &'a str,
            reason: &'a str,
        }
        Wire {
            name: &self.name,
            reason: &self.reason,
        }
        .serialize(serializer)
    }
}

impl<'de> Deserialize<'de> for SystemCall {
    fn deserialize<D: serde::Deserializer<'de>>(deserializer: D) -> Result<Self, D::Error> {
        #[derive(Deserialize)]
        struct Wire {
            name: String,
            reason: String,
        }
        let wire = Wire::deserialize(deserializer)?;
        Self::new(wire.name, wire.reason).map_err(serde::de::Error::custom)
    }
}

impl SystemCall {
    pub const ENTITY_TYPE: &'static str = "System";

    pub fn new(name: impl Into<Arc<str>>, reason: impl Into<Arc<str>>) -> Result<Self, AuthzError> {
        let name = name.into();
        let reason = reason.into();
        if name.is_empty()
            || name.len() > MAX_SYSTEM_CALL_NAME_BYTES
            || name
                .bytes()
                .any(|b| b.is_ascii_whitespace() || b.is_ascii_control())
        {
            return Err(AuthzError::InvalidSystemCall(format!(
                "system call name must be 1..={MAX_SYSTEM_CALL_NAME_BYTES} bytes without whitespace or control characters"
            )));
        }
        let trimmed = reason.trim();
        if trimmed.is_empty() || reason.len() > MAX_SYSTEM_CALL_REASON_BYTES {
            return Err(AuthzError::InvalidSystemCall(format!(
                "system call reason must be 1..={MAX_SYSTEM_CALL_REASON_BYTES} non-whitespace bytes"
            )));
        }
        Ok(Self { name, reason })
    }

    pub fn name(&self) -> &str {
        &self.name
    }

    pub fn reason(&self) -> &str {
        &self.reason
    }

    pub fn principal_uid(&self) -> PrincipalUid {
        PrincipalUid {
            entity_type: Arc::from(Self::ENTITY_TYPE),
            id: Arc::clone(&self.name),
        }
    }

    pub fn to_actor(&self) -> crate::audit::Actor {
        crate::audit::Actor::new(Self::ENTITY_TYPE, Arc::clone(&self.name))
            .expect("SystemCall name is validated")
    }
}
