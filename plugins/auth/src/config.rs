use crate::{JwtConfig, StatefulAuthConfig};
use kxed_core::{ConfigError, ConfigSection};
use serde::Deserialize;
use serde_json::{json, Value};
use std::collections::HashSet;

const MAX_PATH_RULES: usize = 64;
const MAX_PATH_BYTES: usize = 256;
const MAX_ARGON2_CONCURRENCY: usize = 32;
const MAX_ARGON2_MEMORY_KIB: u32 = 262_144;
const MAX_ARGON2_TOTAL_MEMORY_KIB: u64 = 524_288;
const MAX_ARGON2_TOTAL_WORK_KIB_PASSES: u64 = 4_194_304;

#[derive(Deserialize)]
pub struct AuthConfig {
    pub default_policy: AuthPolicy,
    #[serde(default)]
    pub anonymous_paths: Vec<String>,
    #[serde(default)]
    pub required_paths: Vec<String>,
    pub max_bearer_bytes: usize,
    pub password: PasswordConfig,
    pub jwt: JwtConfig,
    #[serde(default)]
    pub stateful: StatefulAuthConfig,
}

#[derive(Clone, Copy, Deserialize, PartialEq, Eq)]
#[serde(rename_all = "snake_case")]
pub enum AuthPolicy {
    Anonymous,
    Required,
}

#[derive(Clone, Copy, Deserialize)]
pub struct PasswordConfig {
    pub max_concurrency: usize,
    pub max_password_bytes: usize,
    pub max_hash_bytes: usize,
    pub max_memory_kib: u32,
    pub max_iterations: u32,
    pub max_parallelism: u32,
}

impl ConfigSection for AuthConfig {
    const NAMESPACE: &'static str = "auth";

    fn defaults() -> Value {
        json!({
            "default_policy": "anonymous",
            "anonymous_paths": [],
            "required_paths": [],
            "max_bearer_bytes": 8_192,
            "stateful": {
                "token_lifetime_seconds": 2_592_000,
                "session_lifetime_seconds": 86_400,
                "session_idle_seconds": 1_800,
                "max_sessions_per_subject": 64,
                "operation_timeout_seconds": 5,
                "cleanup_interval_seconds": 300,
                "cleanup_batch_size": 1_000
            },
            "password": {
                "max_concurrency": 4,
                "max_password_bytes": 1_024,
                "max_hash_bytes": 2_048,
                "max_memory_kib": 65_536,
                "max_iterations": 10,
                "max_parallelism": 16
            },
            "jwt": {
                "enabled": false,
                "issuers": [],
                "audiences": [],
                "clock_skew_secs": 60,
                "reject_expiring_in_less_than_secs": 0,
                "require_expiration": true,
                "validate_not_before": true,
                "require_not_before": false,
                "require_type": false,
                "tenant_claim": null,
                "metadata_claims": [],
                "keys": []
            }
        })
    }

    fn validate(&self) -> Result<(), ConfigError> {
        validate_paths(&self.anonymous_paths, &self.required_paths)?;
        if !(128..=16_384).contains(&self.max_bearer_bytes) {
            return Err(section_error(
                "max_bearer_bytes must be between 128 and 16384",
            ));
        }
        self.password.validate()?;
        self.stateful.validate()?;
        self.jwt.validate()
    }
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
        if !valid_path(path) {
            return Err(section_error(
                "authentication paths must be absolute paths without query or fragment",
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

fn valid_path(path: &str) -> bool {
    !path.is_empty()
        && path.len() <= MAX_PATH_BYTES
        && path.starts_with('/')
        && (path == "/" || !path.ends_with('/'))
        && !path.contains(['?', '#'])
        && !path.bytes().any(|byte| byte < 0x20 || byte == 0x7f)
}

pub(crate) fn section_error(message: impl Into<String>) -> ConfigError {
    ConfigError::Section {
        namespace: AuthConfig::NAMESPACE,
        message: message.into(),
    }
}
