use super::JwtKeyConfig;
use crate::auth::config::{section_error, whole_seconds, AuthConfig};
use kxed_core::{ConfigError, ConfigSection, SecretString};
use serde::Deserialize;
use std::collections::HashSet;
use std::time::Duration;

const MAX_JWT_WINDOW: Duration = Duration::from_secs(300);
const MAX_KEYS: usize = 32;
const MAX_ISSUERS: usize = 16;
const MAX_AUDIENCES: usize = 16;
const MAX_VALUE_BYTES: usize = 512;
const MAX_KID_BYTES: usize = 128;

/// `auth.jwt` 配置段：管理无状态 JWT 的签发方、受众、时间容差、身份声明映射与验签密钥。
#[derive(Deserialize)]
#[non_exhaustive]
pub struct JwtConfig {
    pub enabled: bool,
    /// JWT 身份默认归属的守卫；省略时回退 `auth.default_guard`。
    #[serde(default)]
    pub guard: Option<kxed_core::GuardName>,
    #[serde(default)]
    pub issuers: Vec<String>,
    #[serde(default)]
    pub audiences: Vec<String>,
    #[serde(with = "kxed_duration")]
    pub clock_skew: Duration,
    #[serde(with = "kxed_duration")]
    pub reject_expiring_in_less_than: Duration,
    pub require_expiration: bool,
    pub validate_not_before: bool,
    pub require_not_before: bool,
    pub require_type: bool,
    #[serde(default)]
    pub tenant_claim: Option<String>,
    #[serde(default)]
    pub metadata_claims: Vec<IdentityClaimConfig>,
    /// 单把 HS256 密钥（Base64 编码）简写项，对应环境变量 `KXED__AUTH__JWT__SECRET`；与 `keys` 互斥。
    #[serde(default)]
    pub secret: Option<SecretString>,
    /// 多把验签密钥列表，支持非对称算法、多签发方与密钥轮换。
    #[serde(default)]
    pub keys: Vec<JwtKeyConfig>,
}

/// JWT 自定义声明到 `Identity` 元数据字段的映射规则。
#[derive(Clone, Deserialize)]
#[non_exhaustive]
pub struct IdentityClaimConfig {
    pub name: String,
    pub claim: String,
    #[serde(default)]
    pub required: bool,
}

impl JwtConfig {
    /// `secret` 展开成的 key；遍历 key 的地方都写 `keys.iter().chain(&secret_key)`。
    pub(crate) fn secret_key(&self) -> Option<JwtKeyConfig> {
        self.secret.as_ref().map(JwtKeyConfig::hs256)
    }

    pub(crate) fn validate(&self) -> Result<(), ConfigError> {
        validate_values("jwt.issuers", &self.issuers, MAX_ISSUERS)?;
        validate_values("jwt.audiences", &self.audiences, MAX_AUDIENCES)?;
        // jsonwebtoken 的 leeway 与提前拒绝窗口都是整秒。
        for (name, value) in [
            ("jwt.clock_skew", self.clock_skew),
            (
                "jwt.reject_expiring_in_less_than",
                self.reject_expiring_in_less_than,
            ),
        ] {
            ConfigError::ensure_duration_range(
                AuthConfig::NAMESPACE,
                name,
                value,
                Duration::ZERO,
                MAX_JWT_WINDOW,
            )?;
            whole_seconds(name, value)?;
        }
        if self.require_not_before && !self.validate_not_before {
            return Err(section_error(
                "jwt.require_not_before requires jwt.validate_not_before=true",
            ));
        }
        self.validate_identity_claims()?;
        if self.secret.is_some() && !self.keys.is_empty() {
            return Err(section_error(
                "jwt.secret and jwt.keys are both set; keep jwt.secret for a single HS256 key, or move it into jwt.keys for RS256 and key rotation",
            ));
        }
        self.validate_keys()?;
        if self.enabled
            && ((self.keys.is_empty() && self.secret.is_none())
                || self.issuers.is_empty()
                || self.audiences.is_empty())
        {
            return Err(section_error(
                "enabled JWT authentication requires jwt.secret (or jwt.keys), jwt.issuers, and jwt.audiences",
            ));
        }
        Ok(())
    }

    fn validate_identity_claims(&self) -> Result<(), ConfigError> {
        if self.metadata_claims.len() > kxed_core::MAX_IDENTITY_METADATA_ENTRIES {
            return Err(section_error(
                "jwt.metadata_claims exceed the identity limit",
            ));
        }
        if self
            .tenant_claim
            .as_deref()
            .is_some_and(|name| !valid_claim(name))
        {
            return Err(section_error("jwt.tenant_claim is invalid"));
        }
        let mut names = HashSet::new();
        let mut claims = HashSet::new();
        for mapping in &self.metadata_claims {
            if mapping.name.is_empty()
                || mapping.name.len() > kxed_core::MAX_IDENTITY_METADATA_KEY_BYTES
                || !valid_claim(&mapping.claim)
            {
                return Err(section_error(
                    "jwt.metadata_claims contain an invalid mapping",
                ));
            }
            if !names.insert(mapping.name.as_str()) || !claims.insert(mapping.claim.as_str()) {
                return Err(section_error(
                    "jwt.metadata_claims names and claims must be unique",
                ));
            }
        }
        if self.tenant_claim.as_deref() == Some("sub")
            || claims.contains("sub")
            || self
                .tenant_claim
                .as_ref()
                .is_some_and(|tenant| claims.contains(tenant.as_str()))
        {
            return Err(section_error(
                "jwt identity claims must not consume sub or another claim twice",
            ));
        }
        Ok(())
    }

    fn validate_keys(&self) -> Result<(), ConfigError> {
        if self.keys.len() > MAX_KEYS {
            return Err(section_error("jwt.keys exceed 32 entries"));
        }
        if self.secret.is_some() && self.issuers.len() > 1 {
            return Err(section_error(
                "jwt.secret serves one issuer; with several jwt.issuers declare one jwt.keys entry per issuer",
            ));
        }
        let secret_key = self.secret_key();
        let require_kid = self.keys.len() > 1;
        let mut kids = HashSet::new();
        for key in self.keys.iter().chain(&secret_key) {
            if require_kid && key.kid.is_none() {
                return Err(section_error(
                    "each JWT key requires kid when multiple keys exist",
                ));
            }
            if let Some(kid) = &key.kid {
                if kid.is_empty() || kid.len() > MAX_KID_BYTES || !kids.insert(kid.as_str()) {
                    return Err(section_error("JWT key kid is invalid or duplicated"));
                }
            }
            match &key.issuer {
                Some(issuer) if !self.issuers.contains(issuer) => {
                    return Err(section_error(
                        "JWT key issuer must be listed in jwt.issuers",
                    ));
                }
                None if self.issuers.len() > 1 => {
                    return Err(section_error(
                        "each JWT key requires issuer when multiple issuers exist",
                    ));
                }
                _ => {}
            }
            key.validate()?;
        }
        Ok(())
    }
}

fn validate_values(name: &str, values: &[String], limit: usize) -> Result<(), ConfigError> {
    if values.len() > limit
        || values
            .iter()
            .any(|value| !valid_value(value, MAX_VALUE_BYTES))
    {
        return Err(section_error(format!(
            "{name} are empty, oversized, or too numerous"
        )));
    }
    if values.iter().collect::<HashSet<_>>().len() != values.len() {
        return Err(section_error(format!("{name} contain duplicates")));
    }
    Ok(())
}

fn valid_value(value: &str, max_bytes: usize) -> bool {
    !value.is_empty()
        && value.len() <= max_bytes
        && value.trim() == value
        && !value.bytes().any(|byte| byte < 0x20 || byte == 0x7f)
}

fn valid_claim(value: &str) -> bool {
    !value.is_empty()
        && value.len() <= 128
        && value
            .bytes()
            .all(|byte| byte.is_ascii_alphanumeric() || matches!(byte, b'_' | b'-' | b'.' | b':'))
}
