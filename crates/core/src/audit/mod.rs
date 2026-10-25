//! 审计字段的操作者、作用域与建表定义。业务表与框架内部表共用同一组列和同一种 actor id 类型。

mod actor;
#[doc(hidden)]
pub mod actor_wire;
mod scope;
mod sql;

pub use actor::{Actor, ActorIdValue, Stamp, MAX_ACTOR_ID_BYTES, MAX_ACTOR_TYPE_BYTES};
pub use scope::{
    current_actor, current_request_id, poll_within_request, within_actor, within_current_actor,
    within_request,
};
pub use sql::{
    actor_id_type, actor_id_zero, audit_column_definitions, now_expr, timestamp_type, SqlDialect,
    AUDIT_COLUMNS, MYSQL_VERSION_QUERY,
};

use crate::{ConfigError, ConfigSection};
use serde::Deserialize;
use serde_json::{json, Value};
use std::fmt::{Display, Formatter};

/// 全应用统一的 actor id 列类型，需要与用户表主键一致才能直接关联。
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub enum ActorIdKind {
    BigInt,
    Uuid,
    Varchar(u16),
}

#[derive(Clone, Copy, Debug, Deserialize, PartialEq, Eq)]
#[serde(rename_all = "lowercase")]
pub enum ActorIdType {
    Bigint,
    Uuid,
    Varchar,
}

#[derive(Clone, Debug, Deserialize)]
#[non_exhaustive]
pub struct AuditConfig {
    pub actor_id_type: ActorIdType,
    pub actor_id_length: u16,
}

impl AuditConfig {
    pub fn actor_id_kind(&self) -> ActorIdKind {
        match self.actor_id_type {
            ActorIdType::Bigint => ActorIdKind::BigInt,
            ActorIdType::Uuid => ActorIdKind::Uuid,
            ActorIdType::Varchar => ActorIdKind::Varchar(self.actor_id_length),
        }
    }
}

crate::config_section!(
    AuditConfig,
    cluster_consistent = ["actor_id_type", "actor_id_length"]
);

impl ConfigSection for AuditConfig {
    const NAMESPACE: &'static str = "audit";

    fn defaults() -> Value {
        json!({"actor_id_type": "bigint", "actor_id_length": 64})
    }

    fn validate(&self) -> Result<(), ConfigError> {
        if (1..=255).contains(&self.actor_id_length) {
            Ok(())
        } else {
            Err(ConfigError::section(
                Self::NAMESPACE,
                "actor_id_length must be between 1 and 255",
            ))
        }
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
#[non_exhaustive]
pub enum AuditError {
    InvalidActorType,
    InvalidActorId,
    ActorIdMismatch(ActorIdKind),
}

impl Display for AuditError {
    fn fmt(&self, formatter: &mut Formatter<'_>) -> std::fmt::Result {
        match self {
            Self::InvalidActorType => write!(
                formatter,
                "actor type must be 1..={MAX_ACTOR_TYPE_BYTES} bytes of [a-z][a-z0-9_]*"
            ),
            Self::InvalidActorId => {
                write!(formatter, "actor id must be 1..={MAX_ACTOR_ID_BYTES} bytes")
            }
            Self::ActorIdMismatch(kind) => {
                write!(formatter, "subject is not a canonical {kind:?} actor id")
            }
        }
    }
}

impl std::error::Error for AuditError {}

/// actor 的类型与 id 来自调用方，不合规则是确定的输入错误，重发得到同样结果。
impl crate::CallFailure for AuditError {
    fn code(&self) -> &'static str {
        "invalid_actor"
    }

    fn class(&self) -> crate::FailureClass {
        crate::FailureClass::Settled
    }
}

/// handler、命令与 Task 里 `Actor::new(..)?` 直接按 400 返回。
impl From<AuditError> for crate::AppErr {
    fn from(error: AuditError) -> Self {
        crate::call_failure_error_of(&error, crate::StatusCode::BAD_REQUEST)
    }
}

#[cfg(test)]
mod tests;
