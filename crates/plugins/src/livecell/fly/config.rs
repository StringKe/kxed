use super::dev_login::{validate_min_password_chars, FlyDevLoginConfig};
use super::sso::FlySsoConfig;
use kxed_core::plugin::{PluginResult, ProcessLocalProbe};
use kxed_core::{ConfigError, ConfigSection, ExposeSecret, SecretString};
use kxed_livecell::fly::account::Tenancy;
use kxed_livecell::fly::{TimezoneConfig, TimezoneError, TimezoneSwitcher, ViewerTimezone};
use serde::{Deserialize, Deserializer};
use serde_json::{json, Value};
use std::time::Duration;

/// 强制绑定 TOTP 策略：支持 TOML 中写 `false`、`true` 或角色名列表 `["admin", "owner"]`。
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub enum RequireTotpPolicy {
    #[default]
    Off,
    All,
    Roles(Vec<String>),
}

impl<'de> Deserialize<'de> for RequireTotpPolicy {
    fn deserialize<D: Deserializer<'de>>(deserializer: D) -> Result<Self, D::Error> {
        #[derive(Deserialize)]
        #[serde(untagged)]
        enum Raw {
            Bool(bool),
            Roles(Vec<String>),
        }
        match Raw::deserialize(deserializer)? {
            Raw::Bool(false) => Ok(Self::Off),
            Raw::Bool(true) => Ok(Self::All),
            Raw::Roles(roles) => Ok(Self::Roles(roles)),
        }
    }
}

#[derive(Deserialize)]
#[non_exhaustive]
pub struct FlyAccountConfig {
    /// 密码通过后等待两步验证码的有效期。
    #[serde(with = "kxed_duration")]
    pub challenge_lifetime: Duration,
    pub max_form_bytes: usize,
    pub max_credential_bytes: usize,
    /// `FlyAccountPlugin::seaorm` 加密 TOTP 密钥用的 32 字节密钥，64 个十六进制字符。不写时用 `app.key`，随 `app.previous_keys` 轮换；写了就只用它，轮换前的值写进 `previous_totp_keys`。
    pub totp_key: Option<SecretString>,
    /// 只用于解开轮换前密钥加密的密文的 `totp_key`，校验通过的账户按当前密钥重新加密。
    #[serde(default)]
    pub previous_totp_keys: Vec<SecretString>,
    /// 验证器 App 里显示的服务名。
    pub totp_issuer: String,
    /// 开启后管理员开户与重置密码自动置位 `must_change_password`，用户首次登录必须先改密才能进入业务后台。
    #[serde(default)]
    pub force_password_change_on_reset: bool,
    /// 强制绑定 TOTP 策略：`false` 关闭、`true` 全员强制、`["admin", ...]` 指定角色强制。
    #[serde(default)]
    pub require_totp: RequireTotpPolicy,
    /// 受保护的种子超管用户名列表，禁止在后台停用或删除。
    #[serde(default)]
    pub protected_usernames: Vec<String>,
    /// 租户模式：`single`（默认，单组织无租户感）或 `multi`（显式多租户）。
    #[serde(default)]
    pub tenancy: Tenancy,
    /// 跨应用统一登录态（SSO）配置段 `[fly.accounts.sso]`。
    #[serde(default)]
    pub sso: FlySsoConfig,
    /// 最短密码字符数（缺省沿用安全基线 12）；低于 12 仅允许在 `KXED_ENV=local` 且 debug 构建中使用，下限为 1。
    #[serde(default)]
    pub min_password_chars: Option<usize>,
    /// 本地开发登录页自动预填配置 `[fly.accounts.dev_login]`，仅允许在 `KXED_ENV=local` 且 debug 构建中启用。
    #[serde(default)]
    pub dev_login: Option<FlyDevLoginConfig>,
}

#[cfg(not(feature = "livecell-fly-seaorm"))]
kxed_core::config_section!(
    FlyAccountConfig,
    owners = [crate::livecell::FlyAccountPlugin],
    secret_keys = [
        "totp_key",
        "previous_totp_keys",
        "sso.shared_key",
        "sso.cookie_key",
        "dev_login.password"
    ]
);
#[cfg(feature = "livecell-fly-seaorm")]
kxed_core::config_section!(
    FlyAccountConfig,
    owners = [
        crate::livecell::FlyAccountPlugin,
        crate::livecell::FlyDatabaseAccountPlugin
    ],
    secret_keys = [
        "totp_key",
        "previous_totp_keys",
        "sso.shared_key",
        "sso.cookie_key",
        "dev_login.password"
    ]
);

impl ConfigSection for FlyAccountConfig {
    const NAMESPACE: &'static str = "fly.accounts";

    fn defaults() -> Value {
        json!({
            "challenge_lifetime": "5m",
            "max_form_bytes": 16384,
            "max_credential_bytes": 1024,
            "totp_issuer": "kxed",
            "force_password_change_on_reset": false,
            "require_totp": false,
            "protected_usernames": [],
            "tenancy": "single",
            "sso": {
                "enabled": false,
                "stateless": false,
                "allowed_redirect_hosts": [],
                "revocation": {
                    "mode": "auto",
                    "cache_ttl_secs": 15,
                    "timeout_ms": 1500,
                    "on_hub_unavailable": "fail_closed"
                }
            }
        })
    }

    fn validate(&self) -> Result<(), ConfigError> {
        ConfigError::ensure_duration_range(
            Self::NAMESPACE,
            "challenge_lifetime",
            self.challenge_lifetime,
            Duration::from_secs(30),
            Duration::from_secs(900),
        )?;
        if !(1024..=65536).contains(&self.max_form_bytes) {
            return Err(invalid("max_form_bytes must be between 1024 and 65536"));
        }
        if !(64..=4096).contains(&self.max_credential_bytes)
            || self.max_credential_bytes > self.max_form_bytes / 10
        {
            return Err(invalid("max_credential_bytes must be between 64 and 4096 and fit three URL-encoded credentials in max_form_bytes"));
        }
        if self
            .totp_key
            .iter()
            .chain(&self.previous_totp_keys)
            .any(|key| !is_totp_key(key.expose_secret()))
        {
            return Err(invalid(TOTP_KEY_RULE));
        }
        if self.totp_key.is_none() && !self.previous_totp_keys.is_empty() {
            return Err(invalid("previous_totp_keys requires totp_key; keys derived from app.key rotate with app.previous_keys"));
        }
        if self.totp_issuer.trim().is_empty() || self.totp_issuer.chars().any(char::is_control) {
            return Err(invalid(
                "totp_issuer must be a non-empty name without control characters",
            ));
        }
        if let RequireTotpPolicy::Roles(roles) = &self.require_totp {
            if roles
                .iter()
                .any(|r| r.trim().is_empty() || r.chars().any(char::is_control))
            {
                return Err(invalid(
                    "require_totp roles must be non-empty names without control characters",
                ));
            }
        }
        if self
            .protected_usernames
            .iter()
            .any(|u| u.trim().is_empty() || u.chars().any(char::is_control))
        {
            return Err(invalid(
                "protected_usernames entries must be non-empty names without control characters",
            ));
        }
        self.sso.validate()?;
        validate_min_password_chars(self.min_password_chars)?;
        if let Some(dev_login) = &self.dev_login {
            dev_login.validate()?;
        }
        Ok(())
    }
}

pub(crate) const TOTP_KEY_RULE: &str =
    "totp_key and previous_totp_keys must be 64 hexadecimal characters shared by every process";

fn is_totp_key(key: &str) -> bool {
    key.len() == 64 && key.bytes().all(|byte| byte.is_ascii_hexdigit())
}

/// Fly 账户总是走 session 认证，AuthPlugin 的 cookie 约束对任何 FlyAccountPlugin 都成立；同时在预检阶段拦截非 local 或 release 构建下的开发模式配置。
pub(crate) fn check_type_config(probe: &ProcessLocalProbe) -> PluginResult {
    let session = probe.config::<crate::session::SessionConfig>()?;
    if !session.cookie.http_only || session.cookie.path != "/" {
        return Err("authentication requires an HTTP-only session cookie with path=/".into());
    }
    super::dev_login::check_probe(probe)
}

fn invalid(message: &str) -> ConfigError {
    ConfigError::Section {
        namespace: FlyAccountConfig::NAMESPACE,
        message: message.to_string(),
    }
}

/// `[fly]` 面板通用配置段：声明全站默认业务展示时区与顶栏置顶时区列表。
/// 经 `FlyAccountPlugin` 启动后注入 `FlyAccounts`，由 `Panel::new(..., accounts)` 自动继承。
#[derive(Clone, Default, Deserialize)]
#[serde(deny_unknown_fields)]
#[non_exhaustive]
pub struct FlyConfig {
    /// 全局默认业务展示时区（合法 IANA 标识或旧别名，如 `"Asia/Shanghai"`；省略时默认 `"UTC"`）。
    #[serde(default)]
    pub default_timezone: Option<String>,
    /// 顶栏时区切换器置顶展示的 IANA 时区列表（支持旧别名自动归一化；为空时沿用内置置顶列表）。
    #[serde(default)]
    pub pinned_timezones: Vec<String>,
    /// `[fly.accounts]` 子段由 [`FlyAccountConfig`] 独立校验，这里只接住子树且不在 `Debug` 中打印。
    #[serde(default, rename = "accounts")]
    _accounts: Value,
}

impl std::fmt::Debug for FlyConfig {
    fn fmt(&self, formatter: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        formatter
            .debug_struct("FlyConfig")
            .field("default_timezone", &self.default_timezone)
            .field("pinned_timezones", &self.pinned_timezones)
            .finish_non_exhaustive()
    }
}

impl FlyConfig {
    /// 是否显式配置了默认时区或置顶时区列表。
    pub fn has_timezone_config(&self) -> bool {
        self.default_timezone.is_some() || !self.pinned_timezones.is_empty()
    }

    /// 投影为 `kxed-livecell` 可直接消费的 [`TimezoneConfig`]。
    pub fn timezone_config(&self) -> TimezoneConfig {
        let mut config = TimezoneConfig::new().pinned_timezones(self.pinned_timezones.clone());
        if let Some(default_tz) = &self.default_timezone {
            config = config.default_timezone(default_tz.clone());
        }
        config
    }

    /// 校验并归一化后的默认展示时区（未配置时返回 `UTC`）。
    pub fn normalized_default_timezone(&self) -> Result<ViewerTimezone, TimezoneError> {
        match self.default_timezone.as_deref() {
            Some(raw) => ViewerTimezone::new(raw),
            None => Ok(ViewerTimezone::utc()),
        }
    }

    /// 按 `[fly]` 配置构造 [`TimezoneSwitcher`]。
    pub fn timezone_switcher(&self) -> Result<TimezoneSwitcher, TimezoneError> {
        TimezoneSwitcher::from_config(self)
    }

    /// 按 `[fly]` 配置构造 [`TimezoneSwitcher`]；配置非法时记录警告并优雅回退默认切换器。
    pub fn timezone_switcher_or_default(&self) -> TimezoneSwitcher {
        TimezoneSwitcher::from_config_or_default(Some(self))
    }
}

impl From<&FlyConfig> for TimezoneConfig {
    fn from(config: &FlyConfig) -> Self {
        config.timezone_config()
    }
}

impl From<FlyConfig> for TimezoneConfig {
    fn from(config: FlyConfig) -> Self {
        let mut out = TimezoneConfig::new().pinned_timezones(config.pinned_timezones);
        if let Some(default_tz) = config.default_timezone {
            out = out.default_timezone(default_tz);
        }
        out
    }
}

#[cfg(not(feature = "livecell-fly-seaorm"))]
kxed_core::config_section!(
    FlyConfig,
    owners = [
        crate::livecell::LivecellPlugin,
        crate::livecell::FlyAccountPlugin
    ]
);
#[cfg(feature = "livecell-fly-seaorm")]
kxed_core::config_section!(
    FlyConfig,
    owners = [
        crate::livecell::LivecellPlugin,
        crate::livecell::FlyAccountPlugin,
        crate::livecell::FlyDatabaseAccountPlugin
    ]
);

impl ConfigSection for FlyConfig {
    const NAMESPACE: &'static str = "fly";

    fn defaults() -> Value {
        json!({
            "pinned_timezones": []
        })
    }

    fn validate(&self) -> Result<(), ConfigError> {
        if let Some(raw) = &self.default_timezone {
            ViewerTimezone::normalize_iana(raw).map_err(|err| ConfigError::Section {
                namespace: Self::NAMESPACE,
                message: format!("default_timezone: {err}"),
            })?;
        }
        for raw in &self.pinned_timezones {
            ViewerTimezone::normalize_iana(raw).map_err(|err| ConfigError::Section {
                namespace: Self::NAMESPACE,
                message: format!("pinned_timezones: {err}"),
            })?;
        }
        Ok(())
    }
}
