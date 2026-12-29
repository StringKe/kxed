//! 统一身份配置与声明式 `IdentityPolicy`（支持代码 builder、`identity.toml` 与 `KXED__IDENTITY__*` 环境变量）。

mod credentials;
mod realm;
mod rules;
mod session;

pub use credentials::{
    ApiKeyPolicy, CredentialRules, OAuthRuleConfig, OtpRuleConfig, PasskeyRuleConfig,
    PasswordPolicy, TotpRuleConfig, WithdrawalPinPolicy,
};
pub use realm::{
    ErasurePolicy, PasskeyRealmConfig, RealmConfig, RuntimePolicyOverrides, ScopeRule,
};
pub use rules::{DeleteMode, IdentityRule, ReRegistrationPolicy};
pub use session::{
    AppSessionConfig, CookiePolicy, CookieSameSite, GuestSessionConfig, OverflowPolicy,
    SessionPolicy, SessionTransport, WebSessionConfig,
};

use crate::identity::error::IdentityError;
use crate::identity::model::IdentityType;
use kxed_core::{ConfigError, ConfigSection};
use serde::{Deserialize, Serialize};
use serde_json::{Value, json};
use std::collections::BTreeMap;

/// 身份内核存储后端选择（支持 `memory` 与 `sql` / `database` 别名）。
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum IdentityBackendKind {
    #[default]
    Memory,
    #[serde(alias = "database")]
    Sql,
}

/// `[identity]` TOML / 环境变量配置节。
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[non_exhaustive]
pub struct IdentityConfig {
    #[serde(default)]
    pub backend: IdentityBackendKind,
    #[serde(default = "default_table_prefix")]
    pub table_prefix: String,
    #[serde(default = "default_realm_id")]
    pub default_realm: String,
    #[serde(default)]
    pub enable_auth_events_table: bool,
    #[serde(default)]
    pub enable_merges_table: bool,
    #[serde(default)]
    pub enable_tenancy_tables: bool,
    #[serde(default)]
    pub auth_events_tidb_ttl_days: Option<u32>,
    #[serde(default)]
    pub session_read_cache_ttl_secs: Option<u64>,
    #[serde(default)]
    pub policy: IdentityPolicy,
}

fn default_table_prefix() -> String {
    "kxed".to_owned()
}

fn default_realm_id() -> String {
    "default".to_owned()
}

fn default_true() -> bool {
    true
}

impl Default for IdentityConfig {
    fn default() -> Self {
        Self {
            backend: IdentityBackendKind::Memory,
            table_prefix: default_table_prefix(),
            default_realm: default_realm_id(),
            enable_auth_events_table: true,
            enable_merges_table: false,
            enable_tenancy_tables: false,
            auth_events_tidb_ttl_days: None,
            session_read_cache_ttl_secs: None,
            policy: IdentityPolicy::default(),
        }
    }
}

kxed_core::config_section!(
    IdentityConfig,
    owners = [crate::identity::IdentityPlugin],
    cluster_consistent = ["backend", "table_prefix", "default_realm"]
);

impl ConfigSection for IdentityConfig {
    const NAMESPACE: &'static str = "identity";

    fn defaults() -> Value {
        serde_json::to_value(Self::default()).unwrap_or_else(|_| json!({}))
    }

    fn validate(&self) -> Result<(), ConfigError> {
        kxed_core::database::validate_table_prefix(&self.table_prefix)
            .map_err(|err| ConfigError::section(Self::NAMESPACE, err.to_string()))?;
        if self.default_realm.trim().is_empty() || self.default_realm.len() > 64 {
            return Err(ConfigError::section(
                Self::NAMESPACE,
                "default_realm must be 1..=64 bytes",
            ));
        }
        self.policy
            .validate()
            .map_err(|err| ConfigError::section(Self::NAMESPACE, err.to_string()))?;
        Ok(())
    }
}

/// 声明式身份策略总表：按 Realm、标识类型、凭据类型、会话与删除再注册策略自由开关，零应用硬编码。
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[non_exhaustive]
pub struct IdentityPolicy {
    #[serde(default = "default_true")]
    pub self_registration_enabled: bool,
    #[serde(default)]
    pub invite_only: bool,
    #[serde(default = "default_identity_rules")]
    pub identity_rules: BTreeMap<String, IdentityRule>,
    #[serde(default)]
    pub credentials: CredentialRules,
    #[serde(default)]
    pub sessions: SessionPolicy,
    #[serde(default)]
    pub erasure: ErasurePolicy,
    #[serde(default)]
    pub realms: BTreeMap<String, RealmConfig>,
    #[serde(default = "default_manager_roles")]
    pub protected_manager_roles: Vec<String>,
}

fn default_identity_rules() -> BTreeMap<String, IdentityRule> {
    let mut map = BTreeMap::new();
    map.insert("username".to_owned(), IdentityRule::username_default());
    map.insert("email".to_owned(), IdentityRule::email_default());
    map.insert("phone".to_owned(), IdentityRule::phone_default());
    map
}

fn default_manager_roles() -> Vec<String> {
    vec!["owner".to_owned(), "admin".to_owned()]
}

impl Default for IdentityPolicy {
    fn default() -> Self {
        Self {
            self_registration_enabled: true,
            invite_only: false,
            identity_rules: default_identity_rules(),
            credentials: CredentialRules::default(),
            sessions: SessionPolicy::default(),
            erasure: ErasurePolicy::default(),
            realms: BTreeMap::new(),
            protected_manager_roles: default_manager_roles(),
        }
    }
}

impl IdentityPolicy {
    /// 查找指定 `identity_type` 的全局规则；未显式配置时按前缀通配或默认关闭。
    pub fn rule_for(&self, identity_type: &IdentityType) -> Option<&IdentityRule> {
        lookup_identity_rule(&self.identity_rules, identity_type)
    }

    /// 查找指定 `realm_id` 生效的标识规则（优先读取该 Realm 的 `identity_rules` 覆写，否则回落全局规则）。
    pub fn rule_for_realm(
        &self,
        realm_id: &str,
        identity_type: &IdentityType,
    ) -> Option<&IdentityRule> {
        if let Some(realm) = self.realms.get(realm_id)
            && let Some(rule) = lookup_identity_rule(&realm.identity_rules, identity_type)
        {
            return Some(rule);
        }
        self.rule_for(identity_type)
    }

    /// 返回指定 `realm_id` 在单输入框密码登录时按确定顺序尝试解析的已启用标识类型列表。
    pub fn enabled_login_identifiers(&self, realm_id: &str) -> Vec<IdentityType> {
        let mut out = Vec::new();
        if let Some(realm) = self.realms.get(realm_id)
            && !realm.login_identifiers.is_empty()
        {
            for id_type in &realm.login_identifiers {
                if self
                    .rule_for_realm(realm_id, id_type)
                    .is_some_and(|rule| rule.enabled)
                    && !out.contains(id_type)
                {
                    out.push(id_type.clone());
                }
            }
            return out;
        }
        let mut merged = self.identity_rules.clone();
        if let Some(realm) = self.realms.get(realm_id) {
            for (k, v) in &realm.identity_rules {
                merged.insert(k.clone(), v.clone());
            }
        }
        let mut enabled_types: Vec<IdentityType> = merged
            .iter()
            .filter(|(_, rule)| rule.enabled)
            .filter_map(|(key, _)| IdentityType::parse(key))
            .filter(is_default_password_login_type)
            .collect();
        enabled_types.sort_by(|a, b| {
            default_login_priority(a)
                .cmp(&default_login_priority(b))
                .then_with(|| a.as_db_str().cmp(&b.as_db_str()))
        });
        for id_type in enabled_types {
            if !out.contains(&id_type) {
                out.push(id_type);
            }
        }
        out
    }

    /// 账号删除后的再注册策略：依次取 Realm 规则、全局规则、`erasure` 默认值中第一个写了的值。
    /// `realm_id` 传被删账号所属的 Realm。
    pub fn re_registration_policy_for(
        &self,
        realm_id: &str,
        identity_type: &IdentityType,
    ) -> ReRegistrationPolicy {
        self.realms
            .get(realm_id)
            .and_then(|realm| lookup_identity_rule(&realm.identity_rules, identity_type))
            .and_then(|rule| rule.re_registration)
            .or_else(|| self.rule_for(identity_type)?.re_registration)
            .unwrap_or(self.erasure.default_re_registration)
    }

    /// 解析指定 `realm_id` 的配置（未单独声明时回落至默认空配置）。
    pub fn realm_config(&self, realm_id: &str) -> RealmConfig {
        self.realms
            .get(realm_id)
            .cloned()
            .unwrap_or_else(|| RealmConfig::new(realm_id))
    }

    /// 启动期与配置预检共用的策略合法性硬校验。
    pub fn validate(&self) -> Result<(), IdentityError> {
        self.sessions.validate()?;
        self.credentials.validate()?;
        if !self.credentials.totp.required_for_roles.is_empty() {
            return Err(IdentityError::Configuration(
                "credentials.totp.required_for_roles is not enforced yet; remove this setting"
                    .to_owned(),
            ));
        }
        for (id, realm) in &self.realms {
            if id.trim().is_empty() || id.len() > 64 {
                return Err(IdentityError::Configuration(format!(
                    "invalid realm id: {id}"
                )));
            }
            if let Some(ref sess) = realm.sessions {
                sess.validate()?;
            }
        }
        Ok(())
    }
}

fn lookup_identity_rule<'a>(
    rules: &'a BTreeMap<String, IdentityRule>,
    identity_type: &IdentityType,
) -> Option<&'a IdentityRule> {
    let key = identity_type.as_db_str();
    if let Some(rule) = rules.get(&key) {
        return Some(rule);
    }
    if matches!(identity_type, IdentityType::Oidc(_)) {
        return rules.get("oidc");
    }
    if matches!(identity_type, IdentityType::External { .. }) {
        return rules.get("external");
    }
    None
}

fn is_default_password_login_type(identity_type: &IdentityType) -> bool {
    !matches!(
        identity_type,
        IdentityType::Google | IdentityType::Apple | IdentityType::Facebook | IdentityType::Oidc(_)
    )
}

fn default_login_priority(identity_type: &IdentityType) -> u8 {
    match identity_type {
        IdentityType::Email => 0,
        IdentityType::Phone => 1,
        IdentityType::Username => 2,
        IdentityType::EmployeeNo => 3,
        IdentityType::Telegram => 4,
        IdentityType::External { .. } => 5,
        IdentityType::Google
        | IdentityType::Apple
        | IdentityType::Facebook
        | IdentityType::Oidc(_) => 6,
    }
}
