use super::{Actor, AuditError};
use crate::auth::{AttrValue, AuthzDecision, AuthzRequest, EntityUid, PrincipalUid};
use serde::{Deserialize, Serialize};
use std::borrow::Cow;
use std::collections::BTreeMap;
use std::net::IpAddr;

/// `kxed_audit_log.kind`：全量授权决策审计事件。
pub const AUDIT_KIND_AUTHZ_DECISION: &str = "authz_decision";
/// `kxed_audit_log.kind`：授权模型与实体变更审计事件。
pub const AUDIT_KIND_AUTHZ_CHANGE: &str = "authz_change";

/// 授权决策审计结果分类（100% 全量记录三类结果）。
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum AuthzDecisionOutcome {
    Allow,
    Deny,
    EvaluationError,
}

/// 标准授权决策审计事件结构（对应 `kxed_audit_log` 中 `kind = "authz_decision"`）。
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct AuthzDecisionEvent {
    pub kind: Cow<'static, str>,
    pub request_id: Option<String>,
    pub principal: PrincipalUid,
    pub impersonator: Option<PrincipalUid>,
    pub on_behalf_of: Option<PrincipalUid>,
    pub credential_id: Option<String>,
    pub tenant: Option<String>,
    pub action: String,
    pub resource: Option<EntityUid>,
    pub resource_type: Option<String>,
    pub outcome: AuthzDecisionOutcome,
    pub determining_policies: Vec<String>,
    pub reason_code: String,
    pub errors: Vec<String>,
    pub duration_us: u64,
    pub auth_scheme: Option<String>,
    pub is_restricted_token: bool,
    pub client_ip: Option<IpAddr>,
    #[serde(default, skip_serializing_if = "BTreeMap::is_empty")]
    pub metadata: BTreeMap<String, AttrValue>,
}

impl AuthzDecisionEvent {
    /// 从一次授权请求与判定结果构造全量审计事件（保留双主体、命中策略 `@id`、错误与上下文摘要）。
    pub fn from_request_and_decision(request: &AuthzRequest, decision: &AuthzDecision) -> Self {
        let outcome = if !decision.errors.is_empty() {
            AuthzDecisionOutcome::EvaluationError
        } else if decision.allowed {
            AuthzDecisionOutcome::Allow
        } else {
            AuthzDecisionOutcome::Deny
        };
        Self {
            kind: Cow::Borrowed(AUDIT_KIND_AUTHZ_DECISION),
            request_id: request.context.request_id.clone(),
            principal: request.principal.clone(),
            impersonator: request.context.impersonator.clone(),
            on_behalf_of: request.context.on_behalf_of.clone(),
            credential_id: request.context.credential_id.clone(),
            tenant: request.context.tenant.clone(),
            action: request.action.clone(),
            resource: request.resource.clone(),
            resource_type: request.resource_type.clone(),
            outcome,
            determining_policies: decision.matched_policies.clone(),
            reason_code: decision.reason_code().to_owned(),
            errors: decision.errors.clone(),
            duration_us: decision.duration_us,
            auth_scheme: request.context.auth_scheme.clone(),
            is_restricted_token: request.context.is_restricted_token,
            client_ip: request.context.client_ip,
            metadata: request.context.metadata.clone(),
        }
    }

    #[must_use]
    pub fn with_request_id(mut self, request_id: impl Into<String>) -> Self {
        self.request_id = Some(request_id.into());
        self
    }
}

/// 授权变更类型。
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum AuthzChangeKind {
    PolicyPublished,
    PolicyDeleted,
    EntityCreated,
    EntityUpdated,
    EntityDeleted,
    EdgeGranted,
    EdgeRevoked,
    RoleDeprecated,
    RoleMigrated,
}

/// 标准授权变更审计事件结构（对应 `kxed_audit_log` 中 `kind = "authz_change"`）。
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct AuthzChangeEvent {
    pub kind: Cow<'static, str>,
    pub change_kind: AuthzChangeKind,
    pub request_id: Option<String>,
    pub actor_type: String,
    pub actor_id: Option<String>,
    pub impersonator: Option<PrincipalUid>,
    pub on_behalf_of: Option<PrincipalUid>,
    pub credential_id: Option<String>,
    pub target: EntityUid,
    pub reason: String,
    pub before: Option<serde_json::Value>,
    pub after: Option<serde_json::Value>,
}

impl AuthzChangeEvent {
    /// 构造授权变更审计事件，强制要求非空 `reason`。
    pub fn new(
        change_kind: AuthzChangeKind,
        actor: &Actor,
        target: EntityUid,
        reason: impl Into<String>,
    ) -> Result<Self, AuditError> {
        let reason = reason.into();
        if reason.trim().is_empty() {
            return Err(AuditError::EmptyReason);
        }
        Ok(Self {
            kind: Cow::Borrowed(AUDIT_KIND_AUTHZ_CHANGE),
            change_kind,
            request_id: super::current_request_id(),
            actor_type: actor.entity_type().to_owned(),
            actor_id: actor.entity_id().map(str::to_owned),
            impersonator: actor.impersonator().cloned(),
            on_behalf_of: actor.on_behalf_of().cloned(),
            credential_id: actor.credential_id().map(str::to_owned),
            target,
            reason,
            before: None,
            after: None,
        })
    }

    #[must_use]
    pub fn with_request_id(mut self, request_id: impl Into<String>) -> Self {
        self.request_id = Some(request_id.into());
        self
    }

    #[must_use]
    pub fn with_before(mut self, before: serde_json::Value) -> Self {
        self.before = Some(before);
        self
    }

    #[must_use]
    pub fn with_after(mut self, after: serde_json::Value) -> Self {
        self.after = Some(after);
        self
    }
}
