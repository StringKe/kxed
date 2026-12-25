//! 审计字段的操作者、作用域与建表定义。业务表与框架内部表共用同一组列和同一种 actor id 类型。

mod actor;
#[doc(hidden)]
pub mod actor_wire;
mod events;
mod mapper;
mod scope;
mod sql;

pub use actor::{Actor, ActorIdValue, MAX_ACTOR_ID_BYTES, MAX_ACTOR_TYPE_BYTES, Stamp};
pub use events::{
    AUDIT_KIND_AUTHZ_CHANGE, AUDIT_KIND_AUTHZ_DECISION, AuthzChangeEvent, AuthzChangeKind,
    AuthzDecisionEvent, AuthzDecisionOutcome,
};
pub use mapper::{AuditActorMapper, CanonicalAuditActorKind, MappedAuditActor};
pub use scope::{
    current_actor, current_request_id, poll_within_request, within_actor, within_current_actor,
    within_request,
};
pub use sql::{
    AUDIT_COLUMNS, AuditColumnPart, MYSQL_TABLE_OPTIONS, MYSQL_VERSION_QUERY, SqlDialect,
    actor_id_type, actor_id_zero, audit_column_comment, audit_column_definitions,
    audit_column_parts, now_expr, timestamp_type,
};

use crate::{ConfigError, ConfigSection};
use serde::Deserialize;
use serde_json::{Value, json};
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
    /// 可选审计表前缀（未设置时继承 [`crate::database::AppStorageDefaults`] 或默认 `"kxed"`）。
    #[serde(default)]
    pub table_prefix: Option<String>,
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
        if !(1..=255).contains(&self.actor_id_length) {
            return Err(ConfigError::section(
                Self::NAMESPACE,
                "actor_id_length must be between 1 and 255",
            ));
        }
        if let Some(prefix) = self.table_prefix.as_deref() {
            crate::database::validate_table_prefix(prefix)
                .map_err(|error| ConfigError::section(Self::NAMESPACE, error.to_string()))?;
        }
        Ok(())
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
#[non_exhaustive]
pub enum AuditError {
    InvalidActorType,
    InvalidActorId,
    ActorIdMismatch(ActorIdKind),
    EmptyReason,
}

impl Display for AuditError {
    fn fmt(&self, formatter: &mut Formatter<'_>) -> std::fmt::Result {
        match self {
            Self::InvalidActorType => write!(
                formatter,
                "actor entity type must be 1..={MAX_ACTOR_TYPE_BYTES} bytes of Cedar identifier segments"
            ),
            Self::InvalidActorId => {
                write!(formatter, "actor id must be 1..={MAX_ACTOR_ID_BYTES} bytes")
            }
            Self::ActorIdMismatch(kind) => {
                write!(formatter, "subject is not a canonical {kind:?} actor id")
            }
            Self::EmptyReason => {
                write!(formatter, "audit change event reason must be non-empty")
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
