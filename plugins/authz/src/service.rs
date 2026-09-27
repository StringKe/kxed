use crate::config::valid_request;
use crate::engine::{compile, GuardPolicies, Request};
use crate::unavailable_log::UnavailableLog;
use crate::AuthorizationConfig;
use kxed_core::access::{Grants, GuardAccessRegistry};
use kxed_core::plugin::PluginResult;
use kxed_core::{canonical_path, GuardName, Identity};
use kxed_plugin_auth::AuthConfig;
use std::collections::BTreeMap;
use std::error::Error;
use std::fmt::{Display, Formatter};
use std::sync::Arc;
use std::time::Duration;

/// 每个 guard 一份策略索引：不同用户体系的 subject、角色与策略互不相通。
pub struct AuthorizationService {
    default: GuardName,
    guards: BTreeMap<GuardName, GuardPolicies>,
    unavailable_log: UnavailableLog,
    access: Option<Arc<GuardAccessRegistry>>,
    auth: Arc<AuthConfig>,
    paths: PathPolicy,
}

struct PathPolicy {
    rules: Box<[PathRule]>,
}

struct PathRule {
    prefix: Box<str>,
    public: bool,
}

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
        auth: Arc<AuthConfig>,
    ) -> PluginResult<Self> {
        let guards = compile(config, default)?;
        Ok(Self {
            default: default.clone(),
            unavailable_log: UnavailableLog::new(guards.keys()),
            guards,
            access,
            auth,
            paths: PathPolicy::compile(config),
        })
    }

    /// 未写 `guard` 的策略所属的 guard。
    pub fn default_guard(&self) -> &GuardName {
        &self.default
    }

    /// `object` 是 URL path 形式，按解码后的路径裁决，无法唯一解码时返回 `InvalidRequest`。
    /// 身份的 guard 没有任何策略时拒绝；没有租户的身份只受 `domain = "*"` 的策略约束。
    pub async fn authorize(
        &self,
        identity: &Identity,
        object: &str,
        action: &str,
    ) -> Result<bool, AuthorizationError> {
        let object = canonical_path(object).ok_or(AuthorizationError::InvalidRequest)?;
        self.decide(identity, &object, action).await
    }

    /// 无法唯一解码的路径不是 public。
    pub fn is_public_path(&self, path: &str) -> bool {
        canonical_path(path).is_some_and(|path| self.paths.is_public(&path))
    }

    pub(crate) fn is_public_canonical(&self, path: &str) -> bool {
        self.paths.is_public(path)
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
        let grants = match &self.access {
            Some(access)
                if policies.needs_grants() && access.contains(identity.guard().as_str()) =>
            {
                let guard = identity.guard().as_str();
                let limit = self.auth.stateful_for(guard).operation_timeout_seconds;
                // 挂起的来源按故障处理，否则请求停在授权阶段，既不返回 503 也不计数。
                tokio::time::timeout(Duration::from_secs(limit), access.grants(identity))
                    .await
                    .ok()
                    .and_then(Result::ok)
                    .ok_or_else(|| {
                        self.unavailable(identity, AuthorizationError::GrantsUnavailable)
                    })?
            }
            _ => Grants::default(),
        };
        Ok(policies.decide(&Request {
            subject: identity.subject(),
            domain: identity.tenant().unwrap_or(""),
            object,
            action,
            grants: &grants,
        }))
    }

    /// 503 对外不带原因，guard 与故障类别只进日志。
    fn unavailable(&self, identity: &Identity, error: AuthorizationError) -> AuthorizationError {
        if let Some(suppressed) = self.unavailable_log.admit(identity.guard().as_str()) {
            tracing::warn!(guard = %identity.guard(), error = %error, suppressed, "authorization unavailable");
        }
        error
    }
}

impl PathPolicy {
    fn compile(config: &AuthorizationConfig) -> Self {
        let mut rules = config
            .public_paths
            .iter()
            .map(|path| PathRule {
                prefix: path.as_str().into(),
                public: true,
            })
            .chain(config.protected_paths.iter().map(|path| PathRule {
                prefix: path.as_str().into(),
                public: false,
            }))
            .collect::<Vec<_>>();
        rules.sort_by_key(|rule| std::cmp::Reverse(rule.prefix.len()));
        Self {
            rules: rules.into_boxed_slice(),
        }
    }

    fn is_public(&self, path: &str) -> bool {
        self.rules
            .iter()
            .find(|rule| path_matches(path, &rule.prefix))
            .is_some_and(|rule| rule.public)
    }
}

fn path_matches(path: &str, prefix: &str) -> bool {
    prefix == "/"
        || path == prefix
        || path
            .strip_prefix(prefix)
            .is_some_and(|suffix| suffix.starts_with('/'))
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
