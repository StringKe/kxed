use crate::config::valid_request;
use crate::engine::{compile, GuardPolicies, Request};
use crate::unavailable_log::UnavailableLog;
use crate::AuthorizationConfig;
use kxed_core::access::{AccessError, AccessFailure, Grants, GuardAccessRegistry};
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
    InvalidRequest,
    GrantsUnavailable,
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
            paths: PathPrefixTable::new(
                config
                    .public_paths
                    .iter()
                    .map(|path| (path.as_str(), true))
                    .chain(
                        config
                            .protected_paths
                            .iter()
                            .map(|path| (path.as_str(), false)),
                    ),
            ),
        })
    }

    /// 未写 `guard` 的策略所属的 guard。
    pub fn default_guard(&self) -> &GuardName {
        &self.default
    }

    /// `object` 是 URL path 形式，字面 `?`、`#` 是 query 或 fragment 分隔符，与无法唯一解码一样返回 `InvalidRequest`。
    /// 身份的 guard 没有任何策略时拒绝；没有租户的身份只受 `domain = "*"` 的策略约束。
    pub async fn authorize(
        &self,
        identity: &Identity,
        object: &str,
        action: &str,
    ) -> Result<bool, AuthorizationError> {
        if object.contains(['?', '#']) {
            return Err(AuthorizationError::InvalidRequest);
        }
        let object = canonical_path(object).ok_or(AuthorizationError::InvalidRequest)?;
        self.decide(identity, &object, action).await
    }

    /// 无法唯一解码的路径不是 public。
    pub fn is_public_path(&self, path: &str) -> bool {
        canonical_path(path).is_some_and(|path| self.is_public_canonical(&path))
    }

    pub(crate) fn is_public_canonical(&self, path: &str) -> bool {
        self.paths.lookup(path).copied().unwrap_or(false)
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
                    let failure = AccessFailure {
                        error: AccessError::Unavailable,
                        timed_out: false,
                        elapsed: started.elapsed(),
                    };
                    self.unavailable(identity, failure)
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
                    .grants_detailed(identity)
                    .await
                    .map_err(|failure| self.unavailable(identity, failure))?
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

    /// 503 对外不带原因，guard、故障类别与是否超时只进日志。
    fn unavailable(&self, identity: &Identity, failure: AccessFailure) -> AuthorizationError {
        let error = AuthorizationError::GrantsUnavailable;
        if let Some(suppressed) = self.unavailable_log.admit(identity.guard().as_str()) {
            tracing::warn!(
                guard = %identity.guard(),
                error = %error,
                timed_out = failure.timed_out,
                elapsed = ?failure.elapsed,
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
            Self::InvalidRequest => "authorization request is invalid",
            Self::GrantsUnavailable => "authorization grants are unavailable",
        })
    }
}

impl Error for AuthorizationError {}

impl kxed_core::CallFailure for AuthorizationError {
    fn code(&self) -> &'static str {
        match self {
            Self::InvalidRequest => "authorization_invalid_request",
            Self::GrantsUnavailable => "authorization_unavailable",
        }
    }

    fn class(&self) -> kxed_core::FailureClass {
        match self {
            Self::InvalidRequest => kxed_core::FailureClass::Settled,
            Self::GrantsUnavailable => kxed_core::FailureClass::NotExecuted,
        }
    }
}

impl From<AuthorizationError> for kxed_core::AppErr {
    fn from(error: AuthorizationError) -> Self {
        let status = match error {
            AuthorizationError::InvalidRequest => kxed_core::StatusCode::BAD_REQUEST,
            AuthorizationError::GrantsUnavailable => kxed_core::StatusCode::SERVICE_UNAVAILABLE,
        };
        kxed_core::app_err_of(&error, status)
    }
}

#[cfg(test)]
mod error_tests {
    use super::AuthorizationError;
    use kxed_core::{AppErr, CallFailure, StatusCode};

    #[test]
    fn authorization_errors_map_by_their_failure_class() {
        let invalid = AuthorizationError::InvalidRequest;
        assert!(!invalid.is_retryable() && !invalid.may_have_executed());
        let invalid = AppErr::from(invalid);
        assert_eq!(invalid.status(), StatusCode::BAD_REQUEST);
        assert_eq!(invalid.code(), Some("authorization_invalid_request"));

        assert!(AuthorizationError::GrantsUnavailable.is_retryable());
        let unavailable = AppErr::from(AuthorizationError::GrantsUnavailable);
        assert_eq!(unavailable.status(), StatusCode::SERVICE_UNAVAILABLE);
        assert_eq!(unavailable.code(), Some("authorization_unavailable"));
    }
}
