use crate::auth::config::section_error;
use base64::engine::general_purpose::STANDARD;
use base64::Engine;
use jsonwebtoken::{Algorithm, AlgorithmFamily};
use kxed_core::{ConfigError, ExposeSecret, SecretString};
use serde::Deserialize;
use zeroize::Zeroizing;

const MAX_HMAC_BASE64_BYTES: usize = 8_192;
const MAX_PEM_BYTES: usize = 65_536;

/// 单把 JWT 验签密钥配置。
#[derive(Deserialize)]
#[non_exhaustive]
pub struct JwtKeyConfig {
    #[serde(default)]
    pub kid: Option<String>,
    /// 该密钥绑定的签发方（`iss`）；`jwt.issuers` 超过一项时必填，防止跨签发方冒用。
    #[serde(default)]
    pub issuer: Option<String>,
    /// 该密钥签发的身份所属守卫（省略时取 `jwt.guard`）；不同签发方的密钥须绑定不同守卫。
    #[serde(default)]
    pub guard: Option<kxed_core::GuardName>,
    pub algorithm: JwtAlgorithm,
    pub material: JwtKeyMaterial,
}

/// JWT 验签密钥材料编码格式。
// 内部标签枚举经 ContentDeserializer 反序列化，变体内的未知字段须通过 `deny_unknown_fields` 直接拦截。
#[derive(Deserialize)]
#[serde(tag = "format", deny_unknown_fields, rename_all = "snake_case")]
pub enum JwtKeyMaterial {
    HmacBase64 { value: SecretString },
    Pem { value: SecretString },
}

/// 支持的 JWS 签名与验签算法。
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

impl JwtKeyConfig {
    /// `auth.jwt.secret` 是这把 key 的简写。
    pub(crate) fn hs256(secret: &SecretString) -> Self {
        Self {
            kid: None,
            issuer: None,
            guard: None,
            algorithm: JwtAlgorithm::Hs256,
            material: JwtKeyMaterial::HmacBase64 {
                value: secret.clone(),
            },
        }
    }

    pub(crate) fn validate(&self) -> Result<(), ConfigError> {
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
