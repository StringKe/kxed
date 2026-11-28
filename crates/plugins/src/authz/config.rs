use axum::http::Method;
use kxed_core::{
    canonical_path, is_path_rule, ConfigError, ConfigSection, GuardName, PathPrefixTable,
};
use serde::Deserialize;
use serde_json::{json, Value};
use std::collections::{HashMap, HashSet};

const MAX_POLICIES: usize = 8_192;
const MAX_GROUPING_RULES: usize = 8_192;
const MAX_PATH_RULES: usize = 128;
const MAX_NAME_BYTES: usize = 256;
const MAX_OBJECT_BYTES: usize = 512;
const MAX_ACTION_BYTES: usize = 32;

/// `authorization` 配置段：多域 RBAC 策略、角色归组与公开/保护路径前缀。
#[derive(Deserialize)]
#[non_exhaustive]
pub struct AuthorizationConfig {
    /// 按主体、租户域、路径对象与动作匹配的授权规则表。
    #[serde(default)]
    pub policies: Vec<PolicyRule>,
    /// 指定租户域内主体到角色的归组关系。
    #[serde(default)]
    pub grouping: Vec<GroupingRule>,
    /// 免除路径授权检查的公开路径前缀。
    #[serde(default)]
    pub public_paths: Vec<String>,
    /// 覆盖公开前缀、强制执行路径授权检查的保护路径前缀。
    #[serde(default)]
    pub protected_paths: Vec<String>,
}

/// 策略规则匹配的主体类型：`Role` 同时匹配归组规则与 `GuardAccess` 角色，`Permission` 匹配 `GuardAccess` 权限。
#[derive(Clone, Debug, Deserialize, PartialEq, Eq, Hash)]
#[serde(tag = "kind", content = "name", rename_all = "snake_case")]
pub enum PolicyPrincipal {
    Identity(String),
    Role(String),
    Permission(String),
}

/// 策略规则匹配的动作（大写 HTTP 方法名或通配符 `*`）。
#[derive(Clone, Debug, Deserialize, PartialEq, Eq, Hash)]
#[serde(transparent)]
pub struct PolicyAction(String);

/// 策略对象路径的匹配方式。
#[derive(Clone, Copy, Debug, Default, Deserialize, PartialEq, Eq, Hash)]
#[serde(rename_all = "snake_case")]
pub enum ObjectMatch {
    #[default]
    Exact,
    Prefix,
}

/// 策略规则的裁决效果；任一 `Deny` 命中即覆盖 `Allow`。
#[derive(Clone, Copy, Debug, Deserialize, PartialEq, Eq)]
#[serde(rename_all = "snake_case")]
pub enum PolicyEffect {
    Allow,
    Deny,
}

/// 单条路径与动作授权策略规则；`guard` 缺省取 `auth.default_guard`，`domain = "*"` 匹配任意租户及无租户身份。
#[derive(Clone, Debug, Deserialize)]
pub struct PolicyRule {
    #[serde(default)]
    pub guard: Option<GuardName>,
    pub principal: PolicyPrincipal,
    pub domain: String,
    pub object: String,
    #[serde(default)]
    pub object_match: ObjectMatch,
    pub action: PolicyAction,
    pub effect: PolicyEffect,
}

/// 指定租户域内将 `subject`（用户或下级角色）归入 `role` 的继承规则。
#[derive(Clone, Debug, Deserialize)]
pub struct GroupingRule {
    #[serde(default)]
    pub guard: Option<GuardName>,
    pub subject: String,
    pub role: String,
    pub domain: String,
}

kxed_core::config_section!(
    AuthorizationConfig,
    owners = [crate::authz::AuthorizationPlugin]
);

impl ConfigSection for AuthorizationConfig {
    const NAMESPACE: &'static str = "authorization";

    fn defaults() -> Value {
        json!({
            "policies": [],
            "grouping": [],
            "public_paths": [],
            "protected_paths": []
        })
    }

    fn validate(&self) -> Result<(), ConfigError> {
        validate_policies(&self.policies)?;
        validate_grouping(&self.grouping)?;
        validate_path_rules(&self.public_paths, &self.protected_paths)
    }
}

impl AuthorizationConfig {
    /// 按配置判定路径是否免于外层授权检查，与 [`AuthorizationService::is_public_path`](crate::authz::AuthorizationService::is_public_path) 口径一致。
    pub fn is_public_path(&self, path: &str) -> bool {
        let rules = self.path_rules();
        canonical_path(path).is_some_and(|path| {
            rules.get(&path).copied().unwrap_or_else(|| {
                kxed_runtime::procedure::matches_public_rpc_or_asset(&path)
                    || kxed_runtime::procedure::matches_public_http(&Method::GET, &path)
            })
        })
    }

    /// 值为 true 表示显式 `public_paths`，false 表示显式 `protected_paths`。
    /// `public` procedure 不进入前缀表（避免 `get = "/api"` 放开整棵子树），而在请求期按 HTTP 方法精确匹配。
    pub(crate) fn path_rules(&self) -> PathPrefixTable<bool> {
        let public = self.public_paths.iter().map(|path| (path.as_str(), true));
        let protected = self
            .protected_paths
            .iter()
            .map(|path| (path.as_str(), false));
        PathPrefixTable::new(public.chain(protected))
    }
}

impl PolicyPrincipal {
    pub fn identity(subject: impl Into<String>) -> Self {
        Self::Identity(subject.into())
    }

    pub fn role(role: impl Into<String>) -> Self {
        Self::Role(role.into())
    }

    pub fn permission(permission: impl Into<String>) -> Self {
        Self::Permission(permission.into())
    }

    pub fn name(&self) -> &str {
        match self {
            Self::Identity(subject) => subject,
            Self::Role(role) => role,
            Self::Permission(permission) => permission,
        }
    }
}

impl PolicyAction {
    pub fn method(value: impl Into<String>) -> Self {
        Self(value.into())
    }

    pub fn any() -> Self {
        Self("*".to_owned())
    }

    pub fn as_str(&self) -> &str {
        &self.0
    }
}

fn validate_policies(policies: &[PolicyRule]) -> Result<(), ConfigError> {
    if policies.len() > MAX_POLICIES {
        return Err(section_error("policies exceed 8192 entries"));
    }
    for policy in policies {
        validate_name(policy.principal.name())?;
        if let PolicyPrincipal::Permission(permission) = &policy.principal {
            let grants = kxed_core::access::Grants::permissions_only([permission.as_str()]);
            if permission.contains('*') || grants.is_err() {
                return Err(section_error(
                    "permission principals must be grant names without wildcards",
                ));
            }
        }
        validate_name(&policy.domain)?;
        validate_object(&policy.object)?;
        validate_action(&policy.action)?;
    }
    check_policy_keys(policies, |policy| policy.guard.as_ref()).map_err(section_error)
}

/// config 阶段还不知道默认 guard，按写出的 guard 比较；启动时再按解析后的 guard 比较一次。
pub(crate) fn check_policy_keys<'a>(
    policies: &'a [PolicyRule],
    guard: impl Fn(&'a PolicyRule) -> Option<&'a GuardName>,
) -> Result<(), &'static str> {
    let mut seen = HashMap::new();
    for policy in policies {
        let key = (
            guard(policy),
            &policy.principal,
            policy.domain.as_str(),
            policy.object.as_str(),
            policy.object_match,
            policy.action.as_str(),
        );
        if let Some(effect) = seen.insert(key, policy.effect) {
            return Err(if effect == policy.effect {
                "policies contain a duplicate"
            } else {
                "policies contain conflicting effects"
            });
        }
    }
    Ok(())
}

pub(crate) fn check_grouping_keys<'a>(
    grouping: &'a [GroupingRule],
    guard: impl Fn(&'a GroupingRule) -> Option<&'a GuardName>,
) -> Result<(), &'static str> {
    let mut seen = HashSet::new();
    for rule in grouping {
        if !seen.insert((
            guard(rule),
            rule.subject.as_str(),
            rule.role.as_str(),
            rule.domain.as_str(),
        )) {
            return Err("grouping rules contain a duplicate");
        }
    }
    Ok(())
}

fn validate_grouping(grouping: &[GroupingRule]) -> Result<(), ConfigError> {
    if grouping.len() > MAX_GROUPING_RULES {
        return Err(section_error("grouping rules exceed 8192 entries"));
    }
    for rule in grouping {
        validate_name(&rule.subject)?;
        validate_name(&rule.role)?;
        validate_name(&rule.domain)?;
        if rule.subject == rule.role {
            return Err(section_error("grouping subject and role must differ"));
        }
        if rule.domain == "*" {
            return Err(section_error("grouping rules need a concrete domain"));
        }
    }
    check_grouping_keys(grouping, |rule| rule.guard.as_ref()).map_err(section_error)
}

fn validate_path_rules(public: &[String], protected: &[String]) -> Result<(), ConfigError> {
    if public.len().saturating_add(protected.len()) > MAX_PATH_RULES {
        return Err(section_error("path rules exceed 128 entries"));
    }
    let mut seen = HashSet::new();
    for path in public.iter().chain(protected) {
        validate_path(path)?;
        if !seen.insert(path.as_str()) {
            return Err(section_error("path rules contain a duplicate or conflict"));
        }
    }
    Ok(())
}

fn validate_name(value: &str) -> Result<(), ConfigError> {
    if value.is_empty()
        || value.len() > MAX_NAME_BYTES
        || value.bytes().any(|byte| byte < 0x20 || byte == 0x7f)
    {
        return Err(section_error(
            "authorization names are empty, oversized, or invalid",
        ));
    }
    Ok(())
}

fn validate_object(value: &str) -> Result<(), ConfigError> {
    validate_path(value)?;
    if value.contains('*') {
        return Err(section_error("policy objects must not contain wildcards"));
    }
    Ok(())
}

fn validate_path(value: &str) -> Result<(), ConfigError> {
    if !is_path_rule(value) {
        return Err(section_error(
            "authorization paths must be path rules accepted by kxed_core::is_path_rule, written in decoded form: absolute paths of at most 512 bytes without trailing `/`, `?`, `#`, control characters, %XX escapes, or empty, `.` or `..` segments; a decoded path that still contains `?`, `#` or %XX needs a rule on its parent prefix",
        ));
    }
    Ok(())
}

fn validate_action(action: &PolicyAction) -> Result<(), ConfigError> {
    let value = action.as_str();
    if value == "*" {
        return Ok(());
    }
    if !valid_method(value) {
        return Err(section_error(
            "policy actions must be uppercase HTTP methods or `*`",
        ));
    }
    Ok(())
}

/// `object` 是解码后的路径，`?`、`#` 来自 `%3F`、`%23`，只是段内字符，由父前缀规则裁决。
pub(crate) fn valid_request(object: &str, action: &str) -> bool {
    object.len() <= MAX_OBJECT_BYTES
        && object.starts_with('/')
        && !object.bytes().any(|byte| byte < 0x20 || byte == 0x7f)
        && valid_method(action)
}

fn valid_method(value: &str) -> bool {
    !value.is_empty()
        && value != "*"
        && value.len() <= MAX_ACTION_BYTES
        && !value.bytes().any(|byte| byte.is_ascii_lowercase())
        && Method::from_bytes(value.as_bytes()).is_ok()
}

fn section_error(message: impl Into<String>) -> ConfigError {
    ConfigError::Section {
        namespace: AuthorizationConfig::NAMESPACE,
        message: message.into(),
    }
}
