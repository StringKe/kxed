use super::apple_p256::derive_public_key;
use super::pkce::now_unix_secs;
use super::{OAuthError, OAuthIdentityProfile};
use crate::auth::jwt::crypto::{install_crypto_provider, jsonwebtoken as jwt};
use jsonwebtoken::{Algorithm, EncodingKey, Header};
use kxed_core::{ExposeSecret, SecretString};
use kxed_utils::codec::decode_base64;
use ring::rand::SystemRandom;
use ring::signature::{EcdsaKeyPair, ECDSA_P256_SHA256_FIXED_SIGNING};
use serde::{Deserialize, Serialize};
use std::time::Duration;
use zeroize::Zeroizing;

/// Apple Sign In 签发方与 `client_secret` JWT 受众标识。
pub const APPLE_ISSUER: &str = "https://appleid.apple.com";
/// 默认 Apple `client_secret` ES256 JWT 有效期（5 分钟）。
pub const DEFAULT_APPLE_CLIENT_SECRET_LIFETIME: Duration = Duration::from_secs(300);
/// Apple 官方允许的 `client_secret` JWT 最长有效期（180 天）。
pub const MAX_APPLE_CLIENT_SECRET_LIFETIME: Duration = Duration::from_secs(180 * 24 * 3600);

const MAX_APPLE_USER_JSON_BYTES: usize = 8 * 1024;
const P256_PKCS8_PREFIX: [u8; 36] = [
    0x30, 0x81, 0x87, 0x02, 0x01, 0x00, 0x30, 0x13, 0x06, 0x07, 0x2a, 0x86, 0x48, 0xce, 0x3d, 0x02,
    0x01, 0x06, 0x08, 0x2a, 0x86, 0x48, 0xce, 0x3d, 0x03, 0x01, 0x07, 0x04, 0x6d, 0x30, 0x6b, 0x02,
    0x01, 0x01, 0x04, 0x20,
];
const P256_PKCS8_PUBLIC_TAG: [u8; 5] = [0xa1, 0x44, 0x03, 0x42, 0x00];

/// Apple Sign In 动态签发 ES256 `client_secret` JWT 所需的开发者私钥配置。
#[non_exhaustive]
#[derive(Clone, Debug)]
pub struct AppleClientSecretConfig {
    /// Apple Developer Team ID（写入 JWT `iss`）。
    pub team_id: String,
    /// Apple Sign In 私钥 Key ID（写入 JWT Header `kid`）。
    pub key_id: String,
    /// `.p8` P-256 私钥 PEM（兼容完整 PKCS#8、省略公钥的 Apple `.p8` 与 SEC1 PEM）。
    pub private_key_pem: SecretString,
    /// 动态签发的 `client_secret` JWT 有效期（1 秒至 180 天，默认 5 分钟）。
    pub lifetime: Duration,
}

impl AppleClientSecretConfig {
    /// 使用 Team ID、Key ID 与 `.p8` 私钥 PEM 构造配置（默认有效期 5 分钟）。
    pub fn new(
        team_id: impl Into<String>,
        key_id: impl Into<String>,
        private_key_pem: SecretString,
    ) -> Self {
        Self {
            team_id: team_id.into(),
            key_id: key_id.into(),
            private_key_pem,
            lifetime: DEFAULT_APPLE_CLIENT_SECRET_LIFETIME,
        }
    }

    /// 覆盖签发的 `client_secret` JWT 有效期。
    pub fn with_lifetime(mut self, lifetime: Duration) -> Self {
        self.lifetime = lifetime;
        self
    }
}

#[derive(Serialize)]
struct AppleClientSecretClaims<'a> {
    iss: &'a str,
    iat: i64,
    exp: i64,
    aud: &'a str,
    sub: &'a str,
}

/// 按 Apple Sign In 规范动态签发 ES256 `client_secret` JWT（`alg=ES256`、`kid=key_id`、`aud=https://appleid.apple.com`）。
pub fn generate_apple_client_secret(
    client_id: &str,
    config: &AppleClientSecretConfig,
) -> Result<SecretString, OAuthError> {
    let now = now_unix_secs()?;
    generate_apple_client_secret_at(client_id, config, now)
}

/// 以指定 Unix 秒签发 Apple ES256 `client_secret` JWT。
pub fn generate_apple_client_secret_at(
    client_id: &str,
    config: &AppleClientSecretConfig,
    now_unix: i64,
) -> Result<SecretString, OAuthError> {
    install_crypto_provider();
    let client_id = client_id.trim();
    let team_id = config.team_id.trim();
    let key_id = config.key_id.trim();
    if client_id.is_empty() || team_id.is_empty() || key_id.is_empty() {
        return Err(OAuthError::invalid_config(
            "Apple client_id, team_id, and key_id must not be empty",
        ));
    }
    if config.lifetime.is_zero() || config.lifetime > MAX_APPLE_CLIENT_SECRET_LIFETIME {
        return Err(OAuthError::invalid_config(
            "Apple client_secret lifetime must be between 1 second and 180 days",
        ));
    }
    let pkcs8 = normalize_p256_pkcs8_pem(config.private_key_pem.expose_secret())?;
    let encoding_key = EncodingKey::from_ec_der(&pkcs8);
    let mut header = Header::new(Algorithm::ES256);
    header.kid = Some(key_id.to_owned());
    let claims = AppleClientSecretClaims {
        iss: team_id,
        iat: now_unix,
        exp: now_unix.saturating_add(config.lifetime.as_secs() as i64),
        aud: APPLE_ISSUER,
        sub: client_id,
    };
    let token = jwt::encode(&header, &claims, &encoding_key).map_err(|error| {
        OAuthError::invalid_config(format!("failed to sign Apple client_secret JWT: {error}"))
    })?;
    Ok(SecretString::from(token))
}

fn normalize_p256_pkcs8_pem(pem: &str) -> Result<Zeroizing<Vec<u8>>, OAuthError> {
    let der = decode_pem_body(pem)?;
    let rng = SystemRandom::new();
    if EcdsaKeyPair::from_pkcs8(&ECDSA_P256_SHA256_FIXED_SIGNING, &der, &rng).is_ok() {
        return Ok(der);
    }
    // 兼容 Apple Developer 下载的不含 `[1] publicKey` 的 PKCS#8 v1 与 SEC1 ECPrivateKey。
    let scalar = extract_raw_p256_scalar(&der)?;
    let public_key = derive_public_key(&scalar)?;
    let mut normalized = Zeroizing::new([0u8; 138]);
    normalized[..36].copy_from_slice(&P256_PKCS8_PREFIX);
    normalized[36..68].copy_from_slice(&*scalar);
    normalized[68..73].copy_from_slice(&P256_PKCS8_PUBLIC_TAG);
    normalized[73..138].copy_from_slice(&public_key);
    EcdsaKeyPair::from_pkcs8(&ECDSA_P256_SHA256_FIXED_SIGNING, &*normalized, &rng).map_err(
        |_| OAuthError::invalid_config("Apple P-256 private key rejected by ring"),
    )?;
    Ok(Zeroizing::new(normalized.to_vec()))
}

fn decode_pem_body(pem: &str) -> Result<Zeroizing<Vec<u8>>, OAuthError> {
    let mut lines = pem
        .trim()
        .lines()
        .map(str::trim)
        .filter(|line| !line.is_empty());
    let Some(header) = lines.next() else {
        return Err(OAuthError::invalid_config(
            "Apple private_key_pem must not be empty",
        ));
    };
    if !header.starts_with("-----BEGIN ") || !header.ends_with("-----") {
        return Err(OAuthError::invalid_config(
            "Apple private_key_pem must be a valid PEM block",
        ));
    }
    let mut body = Zeroizing::new(String::new());
    let mut closed = false;
    for line in lines {
        if line.starts_with("-----END ") && line.ends_with("-----") {
            closed = true;
            break;
        }
        body.push_str(line);
    }
    if !closed || body.is_empty() {
        return Err(OAuthError::invalid_config(
            "Apple private_key_pem has unterminated or empty PEM body",
        ));
    }
    decode_base64(&body)
        .map(Zeroizing::new)
        .map_err(|_| OAuthError::invalid_config("Apple private_key_pem contains invalid base64"))
}

fn extract_raw_p256_scalar(der: &[u8]) -> Result<Zeroizing<[u8; 32]>, OAuthError> {
    const MARKER: [u8; 5] = [0x02, 0x01, 0x01, 0x04, 0x20];
    let Some(pos) = der
        .windows(MARKER.len())
        .position(|window| window == MARKER)
    else {
        return Err(OAuthError::invalid_config(
            "unsupported Apple P-256 private key DER format",
        ));
    };
    let start = pos + MARKER.len();
    let Some(slice) = der.get(start..start + 32) else {
        return Err(OAuthError::invalid_config(
            "truncated Apple P-256 private key DER",
        ));
    };
    let mut scalar = Zeroizing::new([0u8; 32]);
    scalar.copy_from_slice(slice);
    Ok(scalar)
}

/// Apple `form_post` 首次授权回调 `user` 表单字段中的姓名结构。
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct AppleUserName {
    #[serde(rename = "firstName", default)]
    pub first_name: Option<String>,
    #[serde(rename = "middleName", default)]
    pub middle_name: Option<String>,
    #[serde(rename = "lastName", default)]
    pub last_name: Option<String>,
}

impl AppleUserName {
    /// 拼接非空的 `firstName`、`middleName`、`lastName` 作为展示名。
    pub fn display_name(&self) -> Option<String> {
        let parts: Vec<&str> = [
            self.first_name.as_deref(),
            self.middle_name.as_deref(),
            self.last_name.as_deref(),
        ]
        .into_iter()
        .flatten()
        .map(str::trim)
        .filter(|part| !part.is_empty())
        .collect();
        (!parts.is_empty()).then(|| parts.join(" "))
    }
}

/// Apple `form_post` 首次授权回调中 `user` 表单字段解析结果。
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct AppleFormPostUser {
    #[serde(default)]
    pub name: Option<AppleUserName>,
    #[serde(default)]
    pub email: Option<String>,
}

impl AppleFormPostUser {
    /// 提取首次授权上报的拼接姓名。
    pub fn display_name(&self) -> Option<String> {
        self.name.as_ref().and_then(AppleUserName::display_name)
    }

    /// 当已验签画像尚无 `display_name` 时补齐首次姓名；不采信未签名表单中的 `email` 提升邮箱验证态。
    pub fn apply_to_profile(&self, profile: &mut OAuthIdentityProfile) {
        if profile.display_name.is_none() {
            profile.display_name = self.display_name();
        }
    }
}

/// 解析 Apple `form_post` 首次回调携带的 `user` JSON 字符串（仅首次授权由 Apple 下发）。
pub fn parse_apple_form_post_user(raw_user_json: &str) -> Result<AppleFormPostUser, OAuthError> {
    let trimmed = raw_user_json.trim();
    if trimmed.is_empty() || trimmed.len() > MAX_APPLE_USER_JSON_BYTES {
        return Err(OAuthError::invalid_input(
            "Apple form_post user JSON is empty or exceeds size limit",
        ));
    }
    serde_json::from_str(trimmed).map_err(|error| {
        OAuthError::invalid_input(format!("invalid Apple form_post user JSON: {error}"))
    })
}
