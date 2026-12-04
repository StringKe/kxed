use crate::auth::{JwtConfig, JwtKeyConfig, StatefulAuthConfig};
use kxed_core::{is_path_rule, ConfigError, ConfigSection, GuardName};
use serde::Deserialize;
use serde_json::{json, Value};
use std::collections::{BTreeMap, HashSet};
use std::time::Duration;

pub(crate) const MAX_PATH_RULES: usize = 64;
const MAX_ARGON2_CONCURRENCY: usize = 32;
const MAX_ARGON2_MEMORY_KIB: u32 = 262_144;
const MAX_ARGON2_TOTAL_MEMORY_KIB: u64 = 524_288;
const MAX_ARGON2_TOTAL_WORK_KIB_PASSES: u64 = 4_194_304;

/// 有状态认证记录存储后端类型。
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, serde::Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum AuthBackendKind {
    #[default]
    Memory,
    #[serde(alias = "valkey")]
    Redis,
    #[serde(alias = "sql")]
    Database,
}

/// `auth` 配置段：定义默认守卫、路径准入策略、密码工作因子、JWT 验签与有状态会话参数。
#[derive(Deserialize)]
#[non_exhaustive]
pub struct AuthConfig {
    #[serde(default)]
    pub backend: AuthBackendKind,
    #[serde(default)]
    pub redis_key_prefix: Option<String>,
    pub default_guard: GuardName,
    pub default_policy: AuthPolicy,
    #[serde(default)]
    pub anonymous_paths: Vec<String>,
    #[serde(default)]
    pub required_paths: Vec<String>,
    #[serde(default)]
    pub guard_paths: Vec<GuardPathConfig>,
    pub max_bearer_bytes: usize,
    pub password: PasswordConfig,
    pub jwt: JwtConfig,
    #[serde(default)]
    pub stateful: StatefulAuthConfig,
    #[serde(default)]
    pub guards: BTreeMap<GuardName, AuthGuardConfig>,
}

/// 路径前缀与主守卫映射规则，按最长前缀优先匹配；未命中前缀的路径落入 `default_guard`。
#[derive(Clone, Deserialize)]
#[non_exhaustive]
pub struct GuardPathConfig {
    pub prefix: String,
    pub guard: GuardName,
}

/// 具名守卫的独立配置覆盖项。
#[derive(Clone, Copy, Default, Deserialize)]
#[non_exhaustive]
pub struct AuthGuardConfig {
    /// 覆盖全局 `auth.stateful` 参数，省略的字段使用内置默认值。
    #[serde(default)]
    pub stateful: Option<StatefulAuthConfig>,
}

impl AuthConfig {
    /// 读取指定 `guard` 生效的有状态认证配置（未单独覆盖时回退 `self.stateful`）。
    pub fn stateful_of(&self, guard: impl AsRef<str>) -> StatefulAuthConfig {
        self.guards
            .get(guard.as_ref())
            .and_then(|config| config.stateful)
            .unwrap_or(self.stateful)
    }

    /// 返回 JWT 身份默认归属的守卫（`jwt.guard` 或 `default_guard`）。
    pub fn jwt_guard(&self) -> &GuardName {
        self.jwt.guard.as_ref().unwrap_or(&self.default_guard)
    }

    /// 返回单把 `key` 签发的 JWT 身份所属守卫：依次取 `key.guard`、`jwt.guard` 与 `default_guard`。
    pub fn jwt_key_guard<'a>(&'a self, key: &'a JwtKeyConfig) -> &'a GuardName {
        key.guard.as_ref().unwrap_or_else(|| self.jwt_guard())
    }

    pub(crate) fn implicit_jwt_guard(&self) -> Option<&GuardName> {
        let implicit = self.jwt.enabled
            && self.jwt.guard.is_none()
            && (self.jwt.secret.is_some() || self.jwt.keys.iter().any(|key| key.guard.is_none()));
        implicit.then_some(&self.default_guard)
    }

    pub(crate) fn jwt_guards(&self) -> impl Iterator<Item = &GuardName> {
        std::iter::once(self.jwt_guard())
            .chain(self.jwt.keys.iter().map(|key| self.jwt_key_guard(key)))
    }

    // Identity 仅携带 guard 与 subject，不同签发方必须隔离在不同 guard 下以防同名 sub 越权。
    fn validate_jwt_issuer_guards(&self) -> Result<(), ConfigError> {
        let mut owners = BTreeMap::new();
        for key in &self.jwt.keys {
            let Some(issuer) =
                key.issuer
                    .as_deref()
                    .or(self.jwt.issuers.first().map(String::as_str))
            else {
                continue;
            };
            if *owners.entry(self.jwt_key_guard(key)).or_insert(issuer) != issuer {
                return Err(section_error(
                    "JWT keys of different issuers must use different guards",
                ));
            }
        }
        Ok(())
    }
}

/// 请求路径的认证准入策略。
#[derive(Clone, Copy, Deserialize, PartialEq, Eq)]
#[serde(rename_all = "snake_case")]
pub enum AuthPolicy {
    /// 允许未登录请求匿名访问。
    Anonymous,
    /// 要求主守卫或请求已认证身份，否则返回 401 或跳转登录页。
    Required,
}

/// Argon2id 密码哈希生成参数与校验资源上限配置。
#[derive(Clone, Copy, Deserialize)]
#[non_exhaustive]
pub struct PasswordConfig {
    pub max_concurrency: usize,
    pub max_password_bytes: usize,
    pub max_hash_bytes: usize,
    pub max_memory_kib: u32,
    pub max_iterations: u32,
    pub max_parallelism: u32,
    /// `PasswordVerifier::hash` 生成新哈希的 Argon2id 内存开销（默认 19 MiB、2 轮、1 路），须不超过对应的 `max_*` 校验上限。
    pub hash_memory_kib: u32,
    pub hash_iterations: u32,
    pub hash_parallelism: u32,
}

kxed_core::config_section!(
    AuthConfig,
    owners = [crate::auth::AuthPlugin],
    secret_keys = ["jwt.secret", "jwt.keys"]
);

impl ConfigSection for AuthConfig {
    const NAMESPACE: &'static str = "auth";

    fn defaults() -> Value {
        json!({
            "backend": "memory",
            "redis_key_prefix": null,
            "default_guard": "user",
            "default_policy": "required",
            "anonymous_paths": [],
            "required_paths": [],
            "guard_paths": [],
            "max_bearer_bytes": 8_192,
            "stateful": {
                "token_lifetime": "7d",
                "session_lifetime": "24h",
                "session_idle_timeout": "30m",
                "remember_lifetime": "30d",
                "max_sessions_per_subject": 64,
                "operation_timeout": "5s",
                "cleanup_interval": "5m",
                "cleanup_batch_size": 1_000,
                "health_check_failure_threshold": 3,
                "revoked_retention": "7d"
            },
            "guards": {},
            "password": {
                "max_concurrency": 4,
                "max_password_bytes": 1_024,
                "max_hash_bytes": 2_048,
                "max_memory_kib": 65_536,
                "max_iterations": 10,
                "max_parallelism": 16,
                "hash_memory_kib": 19_456,
                "hash_iterations": 2,
                "hash_parallelism": 1
            },
            "jwt": {
                "enabled": false,
                "guard": null,
                "issuers": [],
                "audiences": [],
                "clock_skew": "60s",
                "reject_expiring_in_less_than": "0s",
                "require_expiration": true,
                "validate_not_before": true,
                "require_not_before": false,
                "require_type": false,
                "tenant_claim": null,
                "metadata_claims": [],
                "secret": null,
                "keys": []
            }
        })
    }

    fn validate(&self) -> Result<(), ConfigError> {
        validate_paths(&self.anonymous_paths, &self.required_paths)?;
        validate_guard_paths(&self.guard_paths)?;
        if !(128..=16_384).contains(&self.max_bearer_bytes) {
            return Err(section_error(
                "max_bearer_bytes must be between 128 and 16384",
            ));
        }
        if self.guards.len() > kxed_core::MAX_REQUEST_GUARDS {
            return Err(section_error("auth.guards exceed 16 entries"));
        }
        if let Some(prefix) = &self.redis_key_prefix {
            validate_redis_key_prefix(prefix)?;
        }
        self.password.validate()?;
        self.stateful.validate()?;
        for guard in self.guards.values() {
            if let Some(stateful) = &guard.stateful {
                stateful.validate()?;
            }
        }
        self.jwt.validate()?;
        self.validate_jwt_issuer_guards()
    }
}

fn validate_guard_paths(rules: &[GuardPathConfig]) -> Result<(), ConfigError> {
    if rules.len() > MAX_PATH_RULES {
        return Err(section_error("auth.guard_paths exceed 64 entries"));
    }
    let mut seen = HashSet::new();
    for rule in rules {
        if !is_path_rule(&rule.prefix) || !seen.insert(rule.prefix.as_str()) {
            return Err(section_error(
                "auth.guard_paths prefixes must be unique path rules accepted by kxed_core::is_path_rule: decoded absolute paths of at most 512 bytes without trailing `/`, `?`, `#`, control characters, %XX escapes, or empty, `.` or `..` segments; a decoded path that still contains `?`, `#` or %XX needs a rule on its parent prefix",
            ));
        }
    }
    Ok(())
}

impl PasswordConfig {
    fn validate(&self) -> Result<(), ConfigError> {
        if !(1..=MAX_ARGON2_CONCURRENCY).contains(&self.max_concurrency) {
            return Err(section_error(
                "password.max_concurrency must be between 1 and 32",
            ));
        }
        if !(1..=16_384).contains(&self.max_password_bytes) {
            return Err(section_error("password.max_password_bytes is out of range"));
        }
        if !(64..=16_384).contains(&self.max_hash_bytes) {
            return Err(section_error("password.max_hash_bytes is out of range"));
        }
        if !(8..=MAX_ARGON2_MEMORY_KIB).contains(&self.max_memory_kib) {
            return Err(section_error("password.max_memory_kib is out of range"));
        }
        if !(1..=64).contains(&self.max_iterations) {
            return Err(section_error("password.max_iterations is out of range"));
        }
        if !(1..=32).contains(&self.max_parallelism) {
            return Err(section_error("password.max_parallelism is out of range"));
        }
        if !(1..=self.max_parallelism).contains(&self.hash_parallelism)
            || !(8 * self.hash_parallelism..=self.max_memory_kib).contains(&self.hash_memory_kib)
            || !(1..=self.max_iterations).contains(&self.hash_iterations)
        {
            return Err(section_error(
                "password.hash_memory_kib, hash_iterations and hash_parallelism must stay within the max_* verification limits, with at least 8 KiB per lane",
            ));
        }
        let total_memory = (self.max_concurrency as u64) * u64::from(self.max_memory_kib);
        if total_memory > MAX_ARGON2_TOTAL_MEMORY_KIB {
            return Err(section_error(
                "password concurrency and memory limits exceed the 512 MiB budget",
            ));
        }
        let total_work = total_memory * u64::from(self.max_iterations);
        if total_work > MAX_ARGON2_TOTAL_WORK_KIB_PASSES {
            return Err(section_error(
                "password concurrency, memory, and iteration limits exceed the work budget",
            ));
        }
        Ok(())
    }
}

fn validate_paths(anonymous: &[String], required: &[String]) -> Result<(), ConfigError> {
    if anonymous.len().saturating_add(required.len()) > MAX_PATH_RULES {
        return Err(section_error("authentication path rules exceed 64 entries"));
    }
    let mut seen = HashSet::new();
    for path in anonymous.iter().chain(required) {
        if !is_path_rule(path) {
            return Err(section_error(
                "authentication paths must be path rules accepted by kxed_core::is_path_rule: decoded absolute paths of at most 512 bytes without trailing `/`, `?`, `#`, control characters, %XX escapes, or empty, `.` or `..` segments; a decoded path that still contains `?`, `#` or %XX needs a rule on its parent prefix",
            ));
        }
        if !seen.insert(path) {
            return Err(section_error(
                "authentication path rules contain a duplicate",
            ));
        }
    }
    Ok(())
}

pub(crate) fn is_valid_redis_key_prefix(prefix: &str) -> bool {
    !prefix.is_empty()
        && prefix.len() <= 64
        && !prefix.starts_with(':')
        && !prefix.ends_with(':')
        && prefix
            .bytes()
            .all(|b| b.is_ascii_alphanumeric() || b"._-:".contains(&b))
}

fn validate_redis_key_prefix(prefix: &str) -> Result<(), ConfigError> {
    if is_valid_redis_key_prefix(prefix) {
        return Ok(());
    }
    Err(section_error(
        "auth.redis_key_prefix must be 1..=64 ASCII alphanumeric or `._-:` characters without leading or trailing `:`",
    ))
}

pub(crate) fn whole_seconds(name: &str, value: Duration) -> Result<(), ConfigError> {
    if value.subsec_nanos() == 0 {
        return Ok(());
    }
    Err(section_error(format!(
        "{name} must be a whole number of seconds"
    )))
}

pub(crate) fn section_error(message: impl Into<String>) -> ConfigError {
    ConfigError::Section {
        namespace: AuthConfig::NAMESPACE,
        message: message.into(),
    }
}
