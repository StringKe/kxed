use super::{p256, WebPushError};
use base64::engine::general_purpose::{STANDARD, URL_SAFE, URL_SAFE_NO_PAD};
use base64::Engine;
use kxed_core::{ExposeSecret, SecretString};
use ring::rand::SystemRandom;
use ring::signature::{EcdsaKeyPair, KeyPair, ECDSA_P256_SHA256_FIXED_SIGNING};
use serde::Deserialize;
use std::time::Duration;
use url::Url;
use zeroize::Zeroizing;

/// 默认 VAPID JWT 有效期（12 小时，RFC 8292 允许上限为 24 小时）。
pub const DEFAULT_VAPID_EXPIRATION: Duration = Duration::from_secs(12 * 3_600);
/// RFC 8292 规定的 VAPID JWT 有效期上限（24 小时）。
pub const MAX_VAPID_EXPIRATION: Duration = Duration::from_secs(24 * 3_600);
/// 默认消息 TTL（24 小时）。
pub const DEFAULT_WEBPUSH_TTL: u32 = 86_400;

const MIN_VAPID_EXPIRATION: Duration = Duration::from_secs(60);

/// RFC 5958 v1 + RFC 5915 P-256 PKCS#8 DER 前缀（紧接 32 字节原始私钥）。
const P256_PKCS8_PREFIX: [u8; 36] = [
    0x30, 0x81, 0x87, 0x02, 0x01, 0x00, 0x30, 0x13, 0x06, 0x07, 0x2a, 0x86, 0x48, 0xce, 0x3d, 0x02,
    0x01, 0x06, 0x08, 0x2a, 0x86, 0x48, 0xce, 0x3d, 0x03, 0x01, 0x07, 0x04, 0x6d, 0x30, 0x6b, 0x02,
    0x01, 0x01, 0x04, 0x20,
];
/// 32 字节私钥之后的 `[1] BIT STRING publicKey` 头（紧接 65 字节未压缩公钥）。
const P256_PKCS8_PUBLIC_TAG: [u8; 5] = [0xa1, 0x44, 0x03, 0x42, 0x00];

/// Web Push 通道配置。`vapid_private_key` 支持 32 字节原始 P-256 Base64URL 私钥，也支持 PKCS#8 PEM/DER 与 SEC1 EC PEM。
#[derive(Clone, Debug, Deserialize)]
#[serde(deny_unknown_fields)]
#[non_exhaustive]
pub struct WebPushConfig {
    /// RFC 8292 `sub` 声明，必须是 `mailto:` 或 `https://` URI。
    pub subject: String,
    /// P-256 VAPID 私钥（32 字节 Base64URL、PKCS#8 PEM/DER 或 SEC1 EC PEM）。
    pub vapid_private_key: SecretString,
    /// VAPID JWT 签名有效期，默认 12 小时，范围 60 秒到 24 小时。
    #[serde(default = "default_vapid_expiration", with = "kxed_duration")]
    pub vapid_expiration: Duration,
    /// 投递消息未显式指定 `ttl` 时使用的默认 TTL（秒），默认 86400。
    #[serde(default = "default_ttl")]
    pub default_ttl: u32,
    /// 仅用于测试桩场景允许 `http://` endpoint；生产默认 `false` 强制要求 `https://`。
    #[serde(default)]
    pub allow_insecure_http: bool,
}

fn default_vapid_expiration() -> Duration {
    DEFAULT_VAPID_EXPIRATION
}

fn default_ttl() -> u32 {
    DEFAULT_WEBPUSH_TTL
}

impl WebPushConfig {
    pub fn new(subject: impl Into<String>, vapid_private_key: impl Into<SecretString>) -> Self {
        Self {
            subject: subject.into(),
            vapid_private_key: vapid_private_key.into(),
            vapid_expiration: DEFAULT_VAPID_EXPIRATION,
            default_ttl: DEFAULT_WEBPUSH_TTL,
            allow_insecure_http: false,
        }
    }

    #[must_use]
    pub fn with_vapid_expiration(mut self, expiration: Duration) -> Self {
        self.vapid_expiration = expiration;
        self
    }

    #[must_use]
    pub fn with_default_ttl(mut self, ttl: u32) -> Self {
        self.default_ttl = ttl;
        self
    }

    /// 放宽订阅 endpoint 协议为允许 `http://`，仅供本地测试替身使用。
    #[must_use]
    pub fn with_allow_insecure_http(mut self, allow: bool) -> Self {
        self.allow_insecure_http = allow;
        self
    }

    /// 校验主题、有效期与 VAPID 私钥材料。
    pub fn validate(&self) -> Result<(), WebPushError> {
        let _ = self.build_vapid_key()?;
        Ok(())
    }

    /// 推导 65 字节未压缩 P-256 公钥并编码为无填充 Base64URL（供前端 `applicationServerKey` 与 VAPID `k` 参数使用）。
    pub fn vapid_public_key_base64url(&self) -> Result<String, WebPushError> {
        Ok(self.build_vapid_key()?.public_key_b64)
    }

    pub(super) fn build_vapid_key(&self) -> Result<ParsedVapidKey, WebPushError> {
        validate_subject(&self.subject)?;
        if self.vapid_expiration < MIN_VAPID_EXPIRATION
            || self.vapid_expiration > MAX_VAPID_EXPIRATION
        {
            return Err(WebPushError::InvalidConfig(format!(
                "vapid_expiration must be between {}s and {}s",
                MIN_VAPID_EXPIRATION.as_secs(),
                MAX_VAPID_EXPIRATION.as_secs()
            )));
        }
        let key_pair = parse_p256_key_pair(self.vapid_private_key.expose_secret())?;
        let public_bytes = key_pair.public_key().as_ref();
        if public_bytes.len() != 65 || public_bytes[0] != 0x04 {
            return Err(WebPushError::InvalidConfig(
                "derived VAPID public key is not an uncompressed P-256 point".to_owned(),
            ));
        }
        let public_key_b64 = URL_SAFE_NO_PAD.encode(public_bytes);
        Ok(ParsedVapidKey {
            key_pair,
            public_key_b64,
        })
    }
}

pub(super) struct ParsedVapidKey {
    pub(super) key_pair: EcdsaKeyPair,
    pub(super) public_key_b64: String,
}

fn validate_subject(subject: &str) -> Result<(), WebPushError> {
    let trimmed = subject.trim();
    if trimmed.is_empty() || trimmed != subject {
        return Err(WebPushError::InvalidConfig(
            "VAPID subject must be non-empty without surrounding whitespace".to_owned(),
        ));
    }
    if let Some(mailbox) = trimmed.strip_prefix("mailto:") {
        if mailbox.is_empty() || !mailbox.contains('@') || mailbox.chars().any(char::is_whitespace)
        {
            return Err(WebPushError::InvalidConfig(
                "VAPID mailto subject must contain a valid email address".to_owned(),
            ));
        }
        return Ok(());
    }
    let parsed = Url::parse(trimmed).map_err(|_| {
        WebPushError::InvalidConfig(
            "VAPID subject must be a `mailto:` or `https://` URI".to_owned(),
        )
    })?;
    if parsed.scheme() != "https" || parsed.host_str().is_none() {
        return Err(WebPushError::InvalidConfig(
            "VAPID subject must use `mailto:` or `https://`".to_owned(),
        ));
    }
    Ok(())
}

pub(super) fn parse_p256_key_pair(raw: &str) -> Result<EcdsaKeyPair, WebPushError> {
    let trimmed = raw.trim();
    if trimmed.is_empty() {
        return Err(WebPushError::InvalidConfig(
            "VAPID private key is empty".to_owned(),
        ));
    }
    let rng = SystemRandom::new();
    if trimmed.contains("-----BEGIN ") {
        let der = decode_pem_body(trimmed)?;
        return key_pair_from_der_or_raw(&der, &rng);
    }
    let decoded = decode_base64_flexible(trimmed)?;
    if decoded.len() == 32 {
        let mut scalar = Zeroizing::new([0u8; 32]);
        scalar.copy_from_slice(&decoded);
        return key_pair_from_raw_scalar(&scalar, &rng);
    }
    key_pair_from_der_or_raw(&decoded, &rng)
}

fn key_pair_from_der_or_raw(der: &[u8], rng: &SystemRandom) -> Result<EcdsaKeyPair, WebPushError> {
    if let Ok(pair) = EcdsaKeyPair::from_pkcs8(&ECDSA_P256_SHA256_FIXED_SIGNING, der, rng) {
        return Ok(pair);
    }
    // 兼容 OpenSSL 生成的省略 `[1] publicKey` 的 PKCS#8 或 SEC1 ECPrivateKey：抽出 32 字节标量并组装标准 PKCS#8 交给 ring 核验。
    let scalar = extract_raw_p256_private_key(der)?;
    key_pair_from_raw_scalar(&scalar, rng)
}

fn key_pair_from_raw_scalar(
    scalar: &[u8; 32],
    rng: &SystemRandom,
) -> Result<EcdsaKeyPair, WebPushError> {
    let public_key = p256::derive_public_key(scalar)?;
    let pkcs8 = build_p256_pkcs8(scalar, &public_key);
    EcdsaKeyPair::from_pkcs8(&ECDSA_P256_SHA256_FIXED_SIGNING, &*pkcs8, rng).map_err(|_| {
        WebPushError::InvalidConfig("VAPID P-256 private key rejected by ring".to_owned())
    })
}

fn build_p256_pkcs8(private_key: &[u8; 32], public_key: &[u8; 65]) -> Zeroizing<[u8; 138]> {
    let mut doc = Zeroizing::new([0u8; 138]);
    doc[..36].copy_from_slice(&P256_PKCS8_PREFIX);
    doc[36..68].copy_from_slice(private_key);
    doc[68..73].copy_from_slice(&P256_PKCS8_PUBLIC_TAG);
    doc[73..138].copy_from_slice(public_key);
    doc
}

fn decode_pem_body(pem: &str) -> Result<Zeroizing<Vec<u8>>, WebPushError> {
    let mut lines = pem.lines().map(str::trim).filter(|line| !line.is_empty());
    let Some(header) = lines.next() else {
        return Err(WebPushError::InvalidConfig("empty PEM key".to_owned()));
    };
    if !header.starts_with("-----BEGIN ") || !header.ends_with("-----") {
        return Err(WebPushError::InvalidConfig(
            "invalid PEM header for VAPID private key".to_owned(),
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
        return Err(WebPushError::InvalidConfig(
            "unterminated PEM block for VAPID private key".to_owned(),
        ));
    }
    STANDARD
        .decode(body.as_bytes())
        .map(Zeroizing::new)
        .map_err(|_| WebPushError::InvalidConfig("invalid base64 inside VAPID PEM key".to_owned()))
}

fn decode_base64_flexible(encoded: &str) -> Result<Zeroizing<Vec<u8>>, WebPushError> {
    URL_SAFE_NO_PAD
        .decode(encoded)
        .or_else(|_| URL_SAFE.decode(encoded))
        .or_else(|_| STANDARD.decode(encoded))
        .map(Zeroizing::new)
        .map_err(|_| {
            WebPushError::InvalidConfig("VAPID private key is not valid base64 or PEM".to_owned())
        })
}

/// 从无公钥 PKCS#8 或 SEC1 `ECPrivateKey` DER 中提取 32 字节私钥标量（标记 `02 01 01 04 20 <32B>`）。
fn extract_raw_p256_private_key(der: &[u8]) -> Result<Zeroizing<[u8; 32]>, WebPushError> {
    const MARKER: [u8; 5] = [0x02, 0x01, 0x01, 0x04, 0x20];
    let Some(pos) = der
        .windows(MARKER.len())
        .position(|window| window == MARKER)
    else {
        return Err(WebPushError::InvalidConfig(
            "unsupported VAPID private key DER format".to_owned(),
        ));
    };
    let start = pos + MARKER.len();
    let Some(slice) = der.get(start..start + 32) else {
        return Err(WebPushError::InvalidConfig(
            "truncated VAPID P-256 private key DER".to_owned(),
        ));
    };
    let mut scalar = Zeroizing::new([0u8; 32]);
    scalar.copy_from_slice(slice);
    Ok(scalar)
}
