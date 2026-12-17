use super::{
    AccessResource, ActionSet, AttrValue, AuthContext, BatchAuthzRequest, ColumnMapping, EntityUid,
    FilterPlan, PrincipalUid,
};
use crate::AppErr;
use serde::{Deserialize, Serialize};
use std::collections::BTreeMap;
use std::future::Future;
use std::pin::Pin;

pub type BoxFuture<'a, T> = Pin<Box<dyn Future<Output = T> + Send + 'a>>;

/// 单条授权判定请求。
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct AuthzRequest {
    pub principal: PrincipalUid,
    pub action: String,
    pub resource: Option<EntityUid>,
    pub resource_type: Option<String>,
    pub resource_attrs: BTreeMap<String, AttrValue>,
    pub context: AuthContext,
}

impl AuthzRequest {
    pub fn new(principal: PrincipalUid, action: impl Into<String>) -> Self {
        Self {
            principal,
            action: action.into(),
            resource: None,
            resource_type: None,
            resource_attrs: BTreeMap::new(),
            context: AuthContext::default(),
        }
    }

    pub fn for_action<A: ActionSet>(principal: PrincipalUid, action: A) -> Self {
        let meta = action.action_meta();
        let mut req = Self::new(principal, meta.id);
        req.resource_type = meta.resource_type.map(str::to_owned);
        req
    }

    pub fn for_resource<A, R>(
        principal: PrincipalUid,
        action: A,
        resource: &R,
        context: AuthContext,
    ) -> Result<Self, AuthzError>
    where
        A: ActionSet,
        R: AccessResource,
    {
        let uid = resource.resource_uid()?;
        Ok(Self {
            principal,
            action: action.action_id().to_owned(),
            resource: Some(uid),
            resource_type: Some(R::ENTITY_TYPE.to_owned()),
            resource_attrs: resource.resource_attrs(),
            context,
        })
    }

    #[must_use]
    pub fn with_resource(
        mut self,
        resource: EntityUid,
        attrs: BTreeMap<String, AttrValue>,
    ) -> Self {
        self.resource_type = Some(resource.entity_type().to_owned());
        self.resource = Some(resource);
        self.resource_attrs = attrs;
        self
    }

    #[must_use]
    pub fn with_resource_type(mut self, resource_type: impl Into<String>) -> Self {
        self.resource_type = Some(resource_type.into());
        self
    }

    #[must_use]
    pub fn with_context(mut self, context: AuthContext) -> Self {
        self.context = context;
        self
    }
}

/// 列表/查询过滤计划请求。
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct FilterRequest {
    pub principal: PrincipalUid,
    pub action: String,
    pub resource_type: String,
    pub column_mappings: Vec<ColumnMapping>,
    pub context: AuthContext,
}

impl FilterRequest {
    pub fn new(
        principal: PrincipalUid,
        action: impl Into<String>,
        resource_type: impl Into<String>,
        column_mappings: Vec<ColumnMapping>,
        context: AuthContext,
    ) -> Self {
        Self {
            principal,
            action: action.into(),
            resource_type: resource_type.into(),
            column_mappings,
            context,
        }
    }

    pub fn for_resource<A, R>(principal: PrincipalUid, action: A, context: AuthContext) -> Self
    where
        A: ActionSet,
        R: AccessResource,
    {
        Self {
            principal,
            action: action.action_id().to_owned(),
            resource_type: R::ENTITY_TYPE.to_owned(),
            column_mappings: R::column_mappings(),
            context,
        }
    }
}

/// 授权拒绝的结构化原因。
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[non_exhaustive]
pub enum DenyReason {
    NoMatchingPermit,
    ExplicitForbid { policy_ids: Vec<String> },
    EvaluationError { errors: Vec<String> },
    RestrictedTokenOutOfScope,
    ImpersonatorRestricted,
    Unauthenticated,
    Other(String),
}

impl DenyReason {
    pub fn reason_code(&self) -> &'static str {
        match self {
            Self::NoMatchingPermit => "auth.no_matching_permit",
            Self::ExplicitForbid { .. } => "auth.explicit_forbid",
            Self::EvaluationError { .. } => "auth.eval_error",
            Self::RestrictedTokenOutOfScope => "auth.restricted_token",
            Self::ImpersonatorRestricted => "auth.impersonator_restricted",
            Self::Unauthenticated => "auth.unauthenticated",
            Self::Other(_) => "auth.denied",
        }
    }
}

/// 授权判定结构化结论（包含决策、命中策略 `@id`、求值错误、拒绝原因与耗时微秒）。
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct AuthzDecision {
    pub allowed: bool,
    pub matched_policies: Vec<String>,
    pub errors: Vec<String>,
    pub deny_reason: Option<DenyReason>,
    pub duration_us: u64,
}

impl AuthzDecision {
    pub fn allow(matched_policies: Vec<String>, duration_us: u64) -> Self {
        Self {
            allowed: true,
            matched_policies,
            errors: Vec::new(),
            deny_reason: None,
            duration_us,
        }
    }

    pub fn deny(matched_policies: Vec<String>, deny_reason: DenyReason, duration_us: u64) -> Self {
        Self {
            allowed: false,
            matched_policies,
            errors: Vec::new(),
            deny_reason: Some(deny_reason),
            duration_us,
        }
    }

    pub fn eval_error(errors: Vec<String>, duration_us: u64) -> Self {
        Self {
            allowed: false,
            matched_policies: Vec::new(),
            deny_reason: Some(DenyReason::EvaluationError {
                errors: errors.clone(),
            }),
            errors,
            duration_us,
        }
    }

    /// 强制执行 fail-closed 不变量：只要存在任意求值错误，一律改写为拒绝。
    #[must_use]
    pub fn enforce_fail_closed(mut self) -> Self {
        if !self.errors.is_empty() {
            self.allowed = false;
            self.deny_reason = Some(DenyReason::EvaluationError {
                errors: self.errors.clone(),
            });
        } else if !self.allowed && self.deny_reason.is_none() {
            self.deny_reason = Some(DenyReason::NoMatchingPermit);
        }
        self
    }

    pub fn is_allowed(&self) -> bool {
        self.allowed && self.errors.is_empty()
    }

    pub fn reason_code(&self) -> &'static str {
        if !self.errors.is_empty() {
            return "auth.eval_error";
        }
        if self.allowed {
            return "auth.allowed";
        }
        self.deny_reason
            .as_ref()
            .map_or("auth.no_matching_permit", DenyReason::reason_code)
    }
}

/// 授权契约错误类型。
#[derive(Debug, Clone, PartialEq, Eq, thiserror::Error)]
#[non_exhaustive]
pub enum AuthzError {
    #[error("entity already exists: {0}")]
    EntityAlreadyExists(String),
    #[error("invalid entity uid: {0}")]
    InvalidEntityUid(String),
    #[error("invalid system call: {0}")]
    InvalidSystemCall(String),
    #[error("invalid route auth declaration: {0}")]
    InvalidRouteAuthDecl(String),
    #[error("authorizer is already set on request context")]
    AlreadySet,
    #[error("authorizer is not registered in application state")]
    AuthorizerNotRegistered,
    #[error("unauthenticated")]
    Unauthenticated,
    #[error("forbidden: {reason}")]
    Forbidden {
        reason: String,
        decision: Option<Box<AuthzDecision>>,
    },
    #[error("filter translation failed: {0}")]
    FilterTranslation(String),
    #[error("schema error: {0}")]
    Schema(String),
    #[error("authorization engine unavailable: {0}")]
    Unavailable(String),
    #[error("internal authorization error: {0}")]
    Internal(String),
}

impl From<AuthzError> for AppErr {
    #[track_caller]
    fn from(error: AuthzError) -> Self {
        match error {
            AuthzError::Unauthenticated => AppErr::unauthorized(),
            AuthzError::Forbidden { .. } => AppErr::forbidden(),
            AuthzError::Unavailable(_) => AppErr::authorization_unavailable(),
            AuthzError::AuthorizerNotRegistered => AppErr::wiring(
                "Authorizer is not registered; install AuthPlugin before calling ctx.auth()",
            )
            .with_code("auth_authorizer_not_registered"),
            AuthzError::EntityAlreadyExists(msg) => {
                AppErr::conflict(msg).with_code("auth_entity_conflict")
            }
            AuthzError::InvalidEntityUid(msg)
            | AuthzError::InvalidSystemCall(msg)
            | AuthzError::InvalidRouteAuthDecl(msg) => AppErr::bad_request(msg),
            AuthzError::AlreadySet
            | AuthzError::FilterTranslation(_)
            | AuthzError::Schema(_)
            | AuthzError::Internal(_) => AppErr::internal(error.to_string()),
        }
    }
}

/// 全框架唯一授权判定与查询过滤契约，由 `plugins::auth::engine` 注册唯一实现。
pub trait Authorizer: Send + Sync + 'static {
    /// 执行单条判定并返回完整结构化诊断报告（不抛 Forbidden 错误）。
    fn inspect<'a>(
        &'a self,
        request: &'a AuthzRequest,
    ) -> BoxFuture<'a, Result<AuthzDecision, AuthzError>>;

    /// 执行单条判定并在拒绝或求值出错时返回 [`AuthzError::Forbidden`]（fail-closed）。
    fn authorize<'a>(
        &'a self,
        request: &'a AuthzRequest,
    ) -> BoxFuture<'a, Result<AuthzDecision, AuthzError>> {
        Box::pin(async move {
            let decision = self.inspect(request).await?.enforce_fail_closed();
            if decision.is_allowed() {
                Ok(decision)
            } else {
                let reason = decision.reason_code().to_owned();
                Err(AuthzError::Forbidden {
                    reason,
                    decision: Some(Box::new(decision)),
                })
            }
        })
    }

    /// 针对列表/查询生成三态过滤计划（供 ORM 翻译为 SQL `WHERE` 或内存求值）。
    fn plan_filter<'a>(
        &'a self,
        request: &'a FilterRequest,
    ) -> BoxFuture<'a, Result<FilterPlan, AuthzError>>;

    /// 批量判定同一主体对一批内存资源的访问权限，返回与输入等长的允许布尔向量。
    fn authorize_batch<'a>(
        &'a self,
        request: &'a BatchAuthzRequest,
    ) -> BoxFuture<'a, Result<Vec<bool>, AuthzError>> {
        super::batch::default_authorize_batch(self, request)
    }
}
