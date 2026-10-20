use crate::config::valid_request;
use crate::engine::{compile, GuardPolicies, Request};
use crate::unavailable_log::UnavailableLog;
use crate::AuthorizationConfig;
use kxed_core::access::{AccessDiagnosticError, AccessError, Grants, GuardAccessRegistry};
use kxed_core::plugin::PluginResult;
use kxed_core::{canonical_path, GuardName, Identity, PathPrefixTable};
use kxed_plugin_auth::{AuthGuards, TokenScope};
use std::collections::BTreeMap;
use std::error::Error;
use std::fmt::{Display, Formatter};
use std::sync::Arc;

/// 每个 guard 一份策略索引：不同用户体系的 subject、角色与策略互不相通。
pub struct AuthorizationService {
    default: GuardName,
    guards: BTreeMap<GuardName, GuardPolicies>,
    unavailable_log: UnavailableLog,
    access: Option<Arc<GuardAccessRegistry>>,
    /// 其他认证 plugin 提供身份时为 `None`，没有 token abilities 可查。
    auth: Option<Arc<AuthGuards>>,
    /// 值为 true 表示 public；未命中任何规则的路径不是 public。
    paths: PathPrefixTable<bool>,
}

#[non_exhaustive]
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum AuthorizationError {
    /// 策略拒绝；只由 [`AuthorizationService::authorize_path`] 返回。
    Forbidden,
    InvalidRequest,
    GrantsUnavailable,
    /// `GuardAccess` 返回的角色或权限不符合 `Grants::new` 的约束，重试不会成功。
    GrantsInvalid,
}

impl AuthorizationService {
    pub(crate) fn build(
        config: &AuthorizationConfig,
        default: &GuardName,
        access: Option<Arc<GuardAccessRegistry>>,
        auth: Option<Arc<AuthGuards>>,
    ) -> PluginResult<Self> {
        let guards = compile(config, default)?;
        Ok(Self {
            default: default.clone(),
            unavailable_log: UnavailableLog::new(guards.keys()),
            guards,
            access,
            auth,
            paths: config.path_rules(),
        })
    }

    /// 未写 `guard` 的策略所属的 guard。
    pub fn default_guard(&self) -> &GuardName {
        &self.default
    }

    /// 按路由策略判定 `identity` 能否以 `method` 访问 `path`，拒绝时返回 `Forbidden`（403 `forbidden`），handler 里 `?` 即可；
    /// 要按结果分支时用 [`Self::allows_path`]。按业务对象判定（作者本人才能改）用 Policy 与 `ctx.authorize(action, &resource)`。
    pub async fn authorize_path(
        &self,
        identity: &Identity,
        path: &str,
        method: &str,
    ) -> Result<(), AuthorizationError> {
        match self.allows_path(identity, path, method).await? {
            true => Ok(()),
            false => Err(AuthorizationError::Forbidden),
        }
    }

    /// `path` 是 URL path 形式，字面 `?`、`#` 是 query 或 fragment 分隔符，与无法唯一解码一样返回 `InvalidRequest`。
    /// 身份的 guard 没有任何策略时拒绝；没有租户的身份只受 `domain = "*"` 的策略约束。
    pub async fn allows_path(
        &self,
        identity: &Identity,
        path: &str,
        method: &str,
    ) -> Result<bool, AuthorizationError> {
        if path.contains(['?', '#']) {
            return Err(AuthorizationError::InvalidRequest);
        }
        let path = canonical_path(path).ok_or(AuthorizationError::InvalidRequest)?;
        self.decide(identity, &path, method).await
    }

    /// 无法唯一解码的路径不是 public。
    pub fn is_public_path(&self, path: &str) -> bool {
        canonical_path(path).is_some_and(|path| self.is_public_canonical(&path))
    }

    pub(crate) fn is_public_canonical(&self, path: &str) -> bool {
        self.paths.get(path).copied().unwrap_or(false)
    }

    pub(crate) fn policy_guards(&self) -> impl Iterator<Item = &GuardName> {
        self.guards.keys()
    }

    pub(crate) async fn decide(
        &self,
        identity: &Identity,
        object: &str,
        action: &str,
    ) -> Result<bool, AuthorizationError> {
        if !valid_request(object, action) {
            return Err(AuthorizationError::InvalidRequest);
        }
        let Some(policies) = self.guards.get(identity.guard().as_str()) else {
            return Ok(false);
        };
        let scope = match &self.auth {
            Some(auth) => {
                let started = std::time::Instant::now();
                auth.token_scope(identity).await.map_err(|_| {
                    let failure = AccessDiagnosticError {
                        error: AccessError::Unavailable,
                        timed_out: false,
                        elapsed: started.elapsed(),
                    };
                    self.grants_failure(identity, failure)
                })?
            }
            None => TokenScope::Account,
        };
        let abilities = match &scope {
            TokenScope::Revoked => return Ok(false),
            TokenScope::Abilities(abilities) => Some(abilities.as_slice()),
            _ => None,
        };
        let grants = match &self.access {
            Some(access)
                if policies.needs_grants() && access.contains(identity.guard().as_str()) =>
            {
                access
                    .diagnose_grants(identity)
                    .await
                    .map_err(|failure| self.grants_failure(identity, failure))?
            }
            _ => Grants::default(),
        };
        Ok(policies.decide(&Request {
            subject: identity.subject(),
            domain: identity.tenant().unwrap_or(""),
            object,
            action,
            grants: &grants,
            abilities,
        }))
    }

    /// 响应不带原因，guard、故障类别与是否超时只进日志。
    fn grants_failure(
        &self,
        identity: &Identity,
        failure: AccessDiagnosticError,
    ) -> AuthorizationError {
        let error = match failure.error {
            AccessError::InvalidGrants(_) => AuthorizationError::GrantsInvalid,
            _ => AuthorizationError::GrantsUnavailable,
        };
        if let Some(suppressed) = self.unavailable_log.admit(identity.guard().as_str()) {
            tracing::warn!(
                guard = %identity.guard(),
                error = %error,
                timed_out = failure.timed_out,
                elapsed_ms = failure.elapsed.as_millis() as u64,
                suppressed,
                "authorization unavailable"
            );
        }
        error
    }
}

impl Display for AuthorizationError {
    fn fmt(&self, formatter: &mut Formatter<'_>) -> std::fmt::Result {
        formatter.write_str(match self {
            Self::Forbidden => "forbidden",
            Self::InvalidRequest => "authorization request is invalid",
            Self::GrantsUnavailable => "authorization grants are unavailable",
            Self::GrantsInvalid => "authorization grants are invalid",
        })
    }
}

impl Error for AuthorizationError {}

impl kxed_core::CallFailure for AuthorizationError {
    fn code(&self) -> &'static str {
        match self {
            Self::Forbidden => "forbidden",
            Self::InvalidRequest => "authorization_invalid_request",
            Self::GrantsUnavailable => "authorization_unavailable",
            Self::GrantsInvalid => "authorization_invalid_grants",
        }
    }

    fn class(&self) -> kxed_core::FailureClass {
        match self {
            Self::Forbidden | Self::InvalidRequest | Self::GrantsInvalid => {
                kxed_core::FailureClass::Settled
            }
            Self::GrantsUnavailable => kxed_core::FailureClass::NotExecuted,
        }
    }
}

impl From<AuthorizationError> for kxed_core::AppErr {
    fn from(error: AuthorizationError) -> Self {
        let status = match error {
            AuthorizationError::Forbidden => kxed_core::StatusCode::FORBIDDEN,
            AuthorizationError::InvalidRequest => kxed_core::StatusCode::BAD_REQUEST,
            AuthorizationError::GrantsUnavailable => kxed_core::StatusCode::SERVICE_UNAVAILABLE,
            AuthorizationError::GrantsInvalid => kxed_core::StatusCode::INTERNAL_SERVER_ERROR,
        };
        kxed_core::call_failure_error_of(&error, status)
    }
}

#[cfg(test)]
mod error_tests {
    use super::AuthorizationError;
    use kxed_core::{AppErr, CallFailure, FailureClass, StatusCode};

    #[test]
    fn authorization_errors_map_by_their_failure_class() {
        let invalid = AuthorizationError::InvalidRequest;
        assert_eq!(invalid.class(), FailureClass::Settled);
        assert!(!invalid.may_have_executed());
        let invalid = AppErr::from(invalid);
        assert_eq!(invalid.status(), StatusCode::BAD_REQUEST);
        assert_eq!(invalid.code(), Some("authorization_invalid_request"));

        assert_eq!(
            AuthorizationError::GrantsUnavailable.class(),
            FailureClass::NotExecuted
        );
        let unavailable = AppErr::from(AuthorizationError::GrantsUnavailable);
        assert_eq!(unavailable.status(), StatusCode::SERVICE_UNAVAILABLE);
        assert_eq!(unavailable.code(), Some("authorization_unavailable"));

        let invalid = AppErr::from(AuthorizationError::GrantsInvalid);
        assert_eq!(invalid.status(), StatusCode::INTERNAL_SERVER_ERROR);
        assert_eq!(invalid.code(), Some("authorization_invalid_grants"));
        assert_eq!(invalid.class(), FailureClass::Settled);

        let forbidden = AppErr::from(AuthorizationError::Forbidden);
        assert_eq!(forbidden.status(), StatusCode::FORBIDDEN);
        assert_eq!(forbidden.code(), Some("forbidden"));
        assert_eq!(forbidden.class(), FailureClass::Settled);
    }
}
