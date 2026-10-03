use crate::config::{section_error, whole_seconds, AuthConfig};
use base64::engine::general_purpose::STANDARD;
use base64::Engine;
use jsonwebtoken::{Algorithm, AlgorithmFamily};
use kxed_core::{ConfigError, ConfigSection, ExposeSecret, SecretString};
use serde::Deserialize;
use std::collections::HashSet;
use std::time::Duration;
use zeroize::Zeroizing;

const MAX_JWT_WINDOW: Duration = Duration::from_secs(300);
const MAX_KEYS: usize = 32;
const MAX_ISSUERS: usize = 16;
const MAX_AUDIENCES: usize = 16;
const MAX_VALUE_BYTES: usize = 512;
const MAX_KID_BYTES: usize = 128;
const MAX_HMAC_BASE64_BYTES: usize = 8_192;
const MAX_PEM_BYTES: usize = 65_536;

#[derive(Deserialize)]
pub struct JwtConfig {
    pub enabled: bool,
    /// JWT 身份所属的 guard，省略时为 `auth.default_guard`。
    #[serde(default)]
    pub guard: Option<kxed_core::GuardName>,
    #[serde(default)]
    pub issuers: Vec<String>,
    #[serde(default)]
    pub audiences: Vec<String>,
    #[serde(with = "humantime_serde")]
    pub clock_skew: Duration,
    #[serde(with = "humantime_serde")]
    pub reject_expiring_in_less_than: Duration,
    pub require_expiration: bool,
    pub validate_not_before: bool,
    pub require_not_before: bool,
    pub require_type: bool,
    #[serde(default)]
    pub tenant_claim: Option<String>,
    #[serde(default)]
    pub metadata_claims: Vec<IdentityClaimConfig>,
    #[serde(default)]
    pub keys: Vec<JwtKeyConfig>,
}

#[derive(Deserialize)]
pub struct JwtKeyConfig {
    #[serde(default)]
    pub kid: Option<String>,
    /// 这把 key 只能签发的 issuer；`jwt.issuers` 多于一个时必填，否则任一 issuer 的 key 都能冒充其他 issuer。
    #[serde(default)]
    pub issuer: Option<String>,
    /// 这把 key 签发的身份所属 guard，省略时为 `jwt.guard`；不同 issuer 必须落在不同 guard，同名 `sub` 才不会成为同一身份。
    #[serde(default)]
    pub guard: Option<kxed_core::GuardName>,
    pub algorithm: JwtAlgorithm,
    pub material: JwtKeyMaterial,
}

// 内部标签枚举经 ContentDeserializer 反序列化，variant 内的未知 key 不触发 serde_ignored 回调，只能在此拒绝。
#[derive(Deserialize)]
#[serde(tag = "format", deny_unknown_fields, rename_all = "snake_case")]
pub enum JwtKeyMaterial {
    HmacBase64 { value: SecretString },
    Pem { value: SecretString },
}

#[derive(Clone, Deserialize)]
pub struct IdentityClaimConfig {
    pub name: String,
    pub claim: String,
    #[serde(default)]
    pub required: bool,
}

#[derive(Clone, Copy, Deserialize, PartialEq, Eq)]
pub enum JwtAlgorithm {
    #[serde(rename = "HS256")]
    Hs256,
    #[serde(rename = "HS384")]
    Hs384,
    #[serde(rename = "HS512")]
    Hs512,
    #[serde(rename = "RS256")]
    Rs256,
    #[serde(rename = "RS384")]
    Rs384,
    #[serde(rename = "RS512")]
    Rs512,
    #[serde(rename = "PS256")]
    Ps256,
    #[serde(rename = "PS384")]
    Ps384,
    #[serde(rename = "PS512")]
    Ps512,
    #[serde(rename = "ES256")]
    Es256,
    #[serde(rename = "ES384")]
    Es384,
    #[serde(rename = "EdDSA")]
    EdDsa,
}

impl JwtConfig {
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
        self.validate_keys()?;
        if self.enabled
            && (self.keys.is_empty() || self.issuers.is_empty() || self.audiences.is_empty())
        {
            return Err(section_error(
                "enabled JWT authentication requires keys, issuers, and audiences",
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
        let require_kid = self.keys.len() > 1;
        let mut kids = HashSet::new();
        for key in &self.keys {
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

impl JwtKeyConfig {
    fn validate(&self) -> Result<(), ConfigError> {
        let format_matches = matches!(
            (self.algorithm.family(), &self.material),
            (AlgorithmFamily::Hmac, JwtKeyMaterial::HmacBase64 { .. })
                | (
                    AlgorithmFamily::Rsa | AlgorithmFamily::Ec | AlgorithmFamily::Ed,
                    JwtKeyMaterial::Pem { .. }
                )
        );
        if !format_matches {
            return Err(section_error("JWT key format does not match its algorithm"));
        }
        match &self.material {
            JwtKeyMaterial::HmacBase64 { value } => {
                validate_material(value.expose_secret(), MAX_HMAC_BASE64_BYTES, true)?;
                validate_hmac_length(self.algorithm, value.expose_secret())?;
            }
            JwtKeyMaterial::Pem { value } => {
                validate_material(value.expose_secret(), MAX_PEM_BYTES, false)?;
            }
        }
        Ok(())
    }
}

impl JwtAlgorithm {
    pub(crate) fn into_jsonwebtoken(self) -> Algorithm {
        match self {
            Self::Hs256 => Algorithm::HS256,
            Self::Hs384 => Algorithm::HS384,
            Self::Hs512 => Algorithm::HS512,
            Self::Rs256 => Algorithm::RS256,
            Self::Rs384 => Algorithm::RS384,
            Self::Rs512 => Algorithm::RS512,
            Self::Ps256 => Algorithm::PS256,
            Self::Ps384 => Algorithm::PS384,
            Self::Ps512 => Algorithm::PS512,
            Self::Es256 => Algorithm::ES256,
            Self::Es384 => Algorithm::ES384,
            Self::EdDsa => Algorithm::EdDSA,
        }
    }

    pub(crate) fn family(self) -> AlgorithmFamily {
        self.into_jsonwebtoken().family()
    }

    /// RFC 7518 3.2：HMAC key 不短于摘要长度。
    pub(crate) fn minimum_hmac_bytes(self) -> usize {
        match self {
            Self::Hs256 => 32,
            Self::Hs384 => 48,
            Self::Hs512 => 64,
            _ => usize::MAX,
        }
    }
}

/// 错误文本只写算法与下限，不回显密钥。
fn validate_hmac_length(algorithm: JwtAlgorithm, value: &str) -> Result<(), ConfigError> {
    let bytes = STANDARD
        .decode(value)
        .map(Zeroizing::new)
        .map_err(|_| section_error("JWT verification key material is not valid base64"))?;
    let minimum = algorithm.minimum_hmac_bytes();
    if bytes.len() < minimum {
        return Err(section_error(format!(
            "JWT verification key for {:?} must decode to at least {minimum} bytes",
            algorithm.into_jsonwebtoken()
        )));
    }
    Ok(())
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

fn validate_material(
    value: &str,
    max_bytes: usize,
    reject_whitespace: bool,
) -> Result<(), ConfigError> {
    if value.is_empty()
        || value.len() > max_bytes
        || value.bytes().any(|byte| byte == 0)
        || (reject_whitespace && value.bytes().any(|byte| byte.is_ascii_whitespace()))
    {
        return Err(section_error(
            "JWT key material is empty or exceeds its boundary",
        ));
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
