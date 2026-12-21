//! 多 Realm 独立配置、作用域规则、自助注销策略与 Settings 运行时热策略覆盖结构。

use crate::identity::config::{DeleteMode, IdentityRule, ReRegistrationPolicy, SessionPolicy};
use crate::identity::model::{IdentityType, UserKind};
use serde::{Deserialize, Serialize};
use std::collections::{BTreeMap, BTreeSet};

/// 标识唯一性作用域规则（生成 `<p>_user_identities.scope_key`）。
#[derive(Clone, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(tag = "kind", rename_all = "snake_case")]
pub enum ScopeRule {
    /// 跨全库全局唯一（`scope_key = "global"`）。
    #[default]
    Global,
    /// 按所属 Realm 独立唯一（`scope_key = "realm:<realm_id>"`）。
    ByRealm,
    /// 显式固定作用域前缀（如 `"region:in"` / `"line:main"`）。
    Fixed { key: String },
}

impl ScopeRule {
    /// 按给定 `realm_id` 与可选显式覆盖计算落库 `scope_key`。
    pub fn resolve(&self, realm_id: &str, explicit_override: Option<&str>) -> String {
        if let Some(ov) = explicit_override.filter(|s| !s.trim().is_empty()) {
            return ov.trim().to_owned();
        }
        match self {
            Self::Global => "global".to_owned(),
            Self::ByRealm => format!("realm:{realm_id}"),
            Self::Fixed { key } => key.clone(),
        }
    }
}

/// 按 Realm 独立的 Passkey Relying Party 配置（支持前台域、后台域与移动端关联域并存）。
#[non_exhaustive]
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct PasskeyRealmConfig {
    pub rp_id: String,
    pub rp_origin: String,
    #[serde(default)]
    pub rp_name: Option<String>,
    #[serde(default)]
    pub allowed_origins: Vec<String>,
}

impl PasskeyRealmConfig {
    pub fn new(rp_id: impl Into<String>, rp_origin: impl Into<String>) -> Self {
        Self {
            rp_id: rp_id.into(),
            rp_origin: rp_origin.into(),
            rp_name: None,
            allowed_origins: Vec::new(),
        }
    }
}

/// 单个用户体系（Realm）的独立覆写配置。
#[non_exhaustive]
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct RealmConfig {
    pub realm_id: String,
    #[serde(default = "default_user_kind")]
    pub default_kind: UserKind,
    #[serde(default)]
    pub sessions: Option<SessionPolicy>,
    #[serde(default)]
    pub passkey: Option<PasskeyRealmConfig>,
    #[serde(default)]
    pub allowed_redirect_origins: Vec<String>,
    #[serde(default)]
    pub default_locale: Option<String>,
    #[serde(default)]
    pub default_timezone: Option<String>,
    /// Realm 级标识规则覆写（按 `IdentityType::as_db_str()` 或 `"oidc"`/`"external"` 匹配，优先于全局 `identity_rules`）。
    #[serde(default)]
    pub identity_rules: BTreeMap<String, IdentityRule>,
    /// 单输入框密码登录时按顺序解析的标识类型列表；为空时按确定默认顺序从本 Realm 已启用标识派生。
    #[serde(default)]
    pub login_identifiers: Vec<IdentityType>,
}

fn default_user_kind() -> UserKind {
    UserKind::Member
}

impl RealmConfig {
    pub fn new(realm_id: impl Into<String>) -> Self {
        Self {
            realm_id: realm_id.into(),
            default_kind: UserKind::Member,
            sessions: None,
            passkey: None,
            allowed_redirect_origins: Vec::new(),
            default_locale: None,
            default_timezone: None,
            identity_rules: BTreeMap::new(),
            login_identifiers: Vec::new(),
        }
    }
}

/// 账号注销与删除策略。
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct ErasurePolicy {
    #[serde(default = "default_true")]
    pub self_service_enabled: bool,
    #[serde(default)]
    pub default_delete_mode: DeleteMode,
    #[serde(default)]
    pub default_re_registration: ReRegistrationPolicy,
    /// 允许自动恢复原号的注销原因白名单（默认仅 `"member_request"`，风控封禁永不恢复）。
    #[serde(default = "default_reopenable_reasons")]
    pub reopenable_reasons: Vec<String>,
}

fn default_true() -> bool {
    true
}

fn default_reopenable_reasons() -> Vec<String> {
    vec!["member_request".to_owned()]
}

impl Default for ErasurePolicy {
    fn default() -> Self {
        Self {
            self_service_enabled: true,
            default_delete_mode: DeleteMode::EraseAnonymize,
            default_re_registration: ReRegistrationPolicy::default(),
            reopenable_reasons: default_reopenable_reasons(),
        }
    }
}

/// 对接 `SettingsPlugin` / `Features` 的运行时热策略覆盖（后台热切换立即生效、无需重启）。
#[derive(Clone, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
#[non_exhaustive]
pub struct RuntimePolicyOverrides {
    /// 覆盖是否允许自助注册（`Some(false)` 可应急暂停注册）。
    #[serde(default)]
    pub self_registration_enabled: Option<bool>,
    /// 覆盖是否开启邀请码准入模式。
    #[serde(default)]
    pub invite_only: Option<bool>,
    /// 覆盖是否暂停签发新 PAT / API Key。
    #[serde(default)]
    pub api_key_issuance_paused: Option<bool>,
    /// 覆盖全员强制要求 MFA（TOTP/Passkey）。
    #[serde(default)]
    pub require_mfa_all: Option<bool>,
    /// 禁止新注册的 Realm 集合（用于按市场应急限流或暂停开放）。
    #[serde(default)]
    pub registration_blocked_realms: BTreeSet<String>,
}
