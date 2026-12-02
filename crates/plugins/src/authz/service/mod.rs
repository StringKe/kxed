mod unavailable_log;

use crate::auth::{AuthGuards, TokenScope};
use crate::authz::config::valid_request;
use crate::authz::engine::{compile, GuardPolicies, Request};
use crate::authz::AuthorizationConfig;
use kxed_core::access::{AccessDiagnosticError, AccessError, Grants, GuardAccessRegistry};
use kxed_core::plugin::PluginResult;
use kxed_core::{canonical_path, GuardName, Identity, PathPrefixTable};
use std::collections::BTreeMap;
use std::error::Error;
use std::fmt::{Display, Formatter};
use std::sync::Arc;
use unavailable_log::UnavailableLog;

/// 按 guard 隔离的多域 RBAC 路由授权服务；不同 guard 的主体、角色与策略相互独立。
pub struct AuthorizationService {
    default: GuardName,
    guards: BTreeMap<GuardName, GuardPolicies>,
    unavailable_log: UnavailableLog,
    access: Option<Arc<GuardAccessRegistry>>,
    /// 其他认证实现提供身份时为 `None`，无 token abilities 可查。
    auth: Option<Arc<AuthGuards>>,
    /// 值为 true 表示显式 `public_paths`，false 表示显式 `protected_paths`。
    paths: PathPrefixTable<bool>,
    transports: Vec<kxed_runtime::procedure::ProcedureTransportEndpoint>,
}

/// 路径与动作授权裁决失败的原因。
#[non_exhaustive]
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum AuthorizationError {
    /// 策略拒绝访问，由 [`AuthorizationService::authorize_path`] 返回。
    Forbidden,
    /// 请求路径或 HTTP 方法不符合规范格式。
    InvalidRequest,
    /// 权限数据源或认证作用域存储暂时不可用。
    GrantsUnavailable,
    /// `GuardAccess` 返回的角色或权限违反 `Grants::new` 约束。
    GrantsInvalid,
}

impl AuthorizationService {
    pub(crate) fn build(
        config: &AuthorizationConfig,
        default: &GuardName,
        access: Option<Arc<GuardAccessRegistry>>,
        auth: Option<Arc<AuthGuards>>,
        transports: Vec<kxed_runtime::procedure::ProcedureTransportEndpoint>,
    ) -> PluginResult<Self> {
        let guards = compile(config, default)?;
        Ok(Self {
            default: default.clone(),
            unavailable_log: UnavailableLog::new(guards.keys()),
            guards,
            access,
            auth,
            paths: config.path_rules(),
            transports,
        })
    }

    /// 未写 `guard` 的策略所属的 guard。
    pub fn default_guard(&self) -> &GuardName {
        &self.default
    }

    /// 校验 `identity` 能否以 `method` 访问 `path`，拒绝时返回 [`AuthorizationError::Forbidden`]（403 `forbidden`）；需布尔结果时调用 [`Self::allows_path`]。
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

    /// 判定 `identity` 能否以 `method` 访问 URL 路径 `path`；含字面 `?`/`#` 或无法唯一解码时返回 [`AuthorizationError::InvalidRequest`]。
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

    /// 无法唯一解码或借百分号编码伪装公开静态前缀的路径不是 public。
    /// 该纯路径入口仅覆盖 `GET` 与基础 RPC/资源前缀；非 `GET` 公开 REST mutation 及 `POST`-only 桥接端点（如 `/jsonrpc`、`/mcp`）以请求期 `is_public_request` 为准。
    pub fn is_public_path(&self, raw_path: &str) -> bool {
        is_public_path_with_rules(&self.paths, raw_path)
    }

    /// 按 HTTP 方法判定请求是否豁免外层路径 RBAC：显式 `protected_paths` 最高，公开白名单要求原始路径（还原非 ASCII 后）与解码路径同时匹配。
    pub(crate) fn is_public_request(
        &self,
        method: &axum::http::Method,
        raw_path: &str,
        canonical_path: &str,
    ) -> bool {
        let Some(wire_path) = kxed_core::decode_non_ascii_path(raw_path) else {
            return false;
        };
        let wire_path = wire_path.as_ref();
        if let Some((prefix, &explicit)) = self.paths.get_matched(canonical_path) {
            return explicit && kxed_core::matches_path_prefix(wire_path, prefix);
        }
        kxed_runtime::procedure::matches_public_http_request(method, wire_path, canonical_path)
            || self
                .transports
                .iter()
                .any(|endpoint| endpoint.matches_request(method, wire_path, canonical_path))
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

pub(crate) fn is_public_path_with_rules(paths: &PathPrefixTable<bool>, raw_path: &str) -> bool {
    canonical_path(raw_path).is_some_and(|canonical| {
        let Some(wire_path) = kxed_core::decode_non_ascii_path(raw_path) else {
            return false;
        };
        let wire_path = wire_path.as_ref();
        if let Some((prefix, &explicit)) = paths.get_matched(&canonical) {
            return explicit && kxed_core::matches_path_prefix(wire_path, prefix);
        }
        (wire_path == canonical.as_ref()
            && kxed_runtime::procedure::matches_public_rpc_or_asset(&canonical))
            || kxed_runtime::procedure::matches_public_http_request(
                &axum::http::Method::GET,
                wire_path,
                &canonical,
            )
    })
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
