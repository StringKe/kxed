use crate::delivery::DeliveryError;
use base64::engine::general_purpose::STANDARD as BASE64;
use base64::Engine;
use ring::rand::SystemRandom;
use ring::signature::{Ed25519KeyPair, KeyPair, UnparsedPublicKey, ED25519};
use sha2::{Digest, Sha256};
use std::sync::Arc;

/// Ed25519 更新清单与吊销列表签名密钥（封装 `ring::signature::Ed25519KeyPair`）。
#[derive(Clone)]
pub struct DeliverySigningKey {
    pair: Arc<Ed25519KeyPair>,
}

impl std::fmt::Debug for DeliverySigningKey {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("DeliverySigningKey")
            .field("public_key", &self.public_key_base64())
            .finish()
    }
}

impl DeliverySigningKey {
    /// 生成新的随机 Ed25519 密钥对（用于开发与测试）。
    pub fn generate() -> Result<Self, DeliveryError> {
        let rng = SystemRandom::new();
        let pkcs8 = Ed25519KeyPair::generate_pkcs8(&rng)
            .map_err(|_| DeliveryError::Crypto("failed to generate Ed25519 key pair".to_owned()))?;
        Self::from_pkcs8(pkcs8.as_ref())
    }

    /// 从 PKCS#8 DER 字节加载 Ed25519 密钥对。
    pub fn from_pkcs8(pkcs8: &[u8]) -> Result<Self, DeliveryError> {
        let pair = Ed25519KeyPair::from_pkcs8_maybe_unchecked(pkcs8)
            .map_err(|_| DeliveryError::Crypto("invalid Ed25519 PKCS#8 private key".to_owned()))?;
        Ok(Self {
            pair: Arc::new(pair),
        })
    }

    /// 从 32 字节原始 Ed25519 私钥种子加载密钥对。
    pub fn from_seed(seed: &[u8]) -> Result<Self, DeliveryError> {
        if seed.len() != 32 {
            return Err(DeliveryError::Crypto(format!(
                "Ed25519 seed must be exactly 32 bytes, got {}",
                seed.len()
            )));
        }
        let pair = Ed25519KeyPair::from_seed_unchecked(seed)
            .map_err(|_| DeliveryError::Crypto("invalid Ed25519 32-byte seed".to_owned()))?;
        Ok(Self {
            pair: Arc::new(pair),
        })
    }

    /// 从 Base64 编码的 32 字节种子或 PKCS#8 DER 加载密钥对。
    pub fn from_base64(encoded: &str) -> Result<Self, DeliveryError> {
        let bytes = BASE64
            .decode(encoded.trim())
            .map_err(|err| DeliveryError::Crypto(format!("invalid base64 signing key: {err}")))?;
        if bytes.len() == 32 {
            Self::from_seed(&bytes)
        } else {
            Self::from_pkcs8(&bytes)
        }
    }

    /// 返回公钥的原始 32 字节。
    pub fn public_key_bytes(&self) -> &[u8] {
        self.pair.public_key().as_ref()
    }

    /// 返回 Base64 编码的 32 字节公钥。
    pub fn public_key_base64(&self) -> String {
        BASE64.encode(self.public_key_bytes())
    }

    /// 对原始载荷（如 `latest.json` 字节）生成 Base64 编码的 Ed25519 分离签名（`latest.json.sig`）。
    pub fn sign_base64(&self, payload: &[u8]) -> String {
        let sig = self.pair.sign(payload);
        BASE64.encode(sig.as_ref())
    }
}

/// 校验 Base64 编码的 Ed25519 公钥与分离签名是否匹配载荷字节（热路径零堆分配栈解码）。
pub fn verify_ed25519_signature(
    public_key_base64: &str,
    payload: &[u8],
    signature_base64: &str,
) -> Result<(), DeliveryError> {
    let pub_trimmed = public_key_base64.trim();
    if pub_trimmed.len() > 64 {
        return Err(DeliveryError::Crypto(
            "invalid base64 public key length".to_owned(),
        ));
    }
    let mut pub_buf = [0u8; 48];
    let pub_len = BASE64
        .decode_slice(pub_trimmed, &mut pub_buf)
        .map_err(|err| DeliveryError::Crypto(format!("invalid base64 public key: {err}")))?;

    let sig_trimmed = signature_base64.trim();
    if sig_trimmed.len() > 128 {
        return Err(DeliveryError::Crypto(
            "invalid base64 signature length".to_owned(),
        ));
    }
    let mut sig_buf = [0u8; 96];
    let sig_len = BASE64
        .decode_slice(sig_trimmed, &mut sig_buf)
        .map_err(|err| DeliveryError::Crypto(format!("invalid base64 signature: {err}")))?;

    let verifier = UnparsedPublicKey::new(&ED25519, &pub_buf[..pub_len]);
    verifier
        .verify(payload, &sig_buf[..sig_len])
        .map_err(|_| DeliveryError::Crypto("Ed25519 signature verification failed".to_owned()))
}

/// 计算字节流的小写 64 位十六进制 SHA-256 摘要。
pub fn sha256_hex(bytes: &[u8]) -> String {
    let digest = Sha256::digest(bytes);
    const_hex::encode(digest)
}

/// 校验 `app_id`：必须为单个安全路径段（非空、非 `.` / `..`、不含 `/`、`\`、`:`、空白或控制字符，长度 <= 128）。
pub fn validate_app_id(app_id: &str) -> Result<(), DeliveryError> {
    validate_segment(app_id, "app_id", 128)
}

/// 校验更新渠道名（如 `stable`、`beta`、`canary`）。
pub fn validate_channel(channel: &str) -> Result<(), DeliveryError> {
    validate_segment(channel, "channel", 64)
}

/// 校验按需分包或子应用标识 `pack_id`（如 `fonts-cjk`、`mini-game-1`、`dict_zh`）。
pub fn validate_pack_id(pack_id: &str) -> Result<(), DeliveryError> {
    validate_segment(pack_id, "pack_id", 128)
}

/// 校验发布资产文件名（如 `bundle-12.kxpkg.zip`、`com.example.app-12.nshpkg`、`MyApp-1.2.0-macos-aarch64.tar.gz`）。
pub fn validate_asset_file_name(file_name: &str) -> Result<(), DeliveryError> {
    validate_segment(file_name, "file_name", 191)
}

/// 校验开放平台目标键（如 `macos-aarch64`、`macos-x86_64`、`windows-x86_64`、`linux-x86_64`、`ios`、`android`、`web`）。
pub fn validate_platform_target(target: &str) -> Result<(), DeliveryError> {
    if target.is_empty() || target.len() > 64 {
        return Err(DeliveryError::InvalidInput(format!(
            "platform target {target:?} must be 1..=64 bytes"
        )));
    }
    let bytes = target.as_bytes();
    if !(bytes[0].is_ascii_lowercase() || bytes[0].is_ascii_digit()) {
        return Err(DeliveryError::InvalidInput(format!(
            "platform target {target:?} must start with lowercase ASCII letter or digit"
        )));
    }
    if !bytes
        .iter()
        .all(|b| b.is_ascii_lowercase() || b.is_ascii_digit() || *b == b'-' || *b == b'_')
    {
        return Err(DeliveryError::InvalidInput(format!(
            "platform target {target:?} must contain only lowercase ASCII letters, digits, '-' or '_'"
        )));
    }
    Ok(())
}

/// 校验分包/子应用相对入口路径（例如 `"index.html"` 或 `"app/index.html"`），禁止绝对路径、路径穿越或协议前缀。
pub fn validate_entry_path(entry: &str) -> Result<(), DeliveryError> {
    if entry.is_empty() || entry.len() > 256 {
        return Err(DeliveryError::InvalidInput(
            "pack entry must be 1..=256 bytes".to_owned(),
        ));
    }
    if entry.starts_with('/')
        || entry.starts_with('\\')
        || entry.contains("://")
        || entry.contains(['\\', '\0', '?', '#'])
        || entry.chars().any(char::is_control)
    {
        return Err(DeliveryError::InvalidInput(format!(
            "pack entry contains forbidden characters: {entry:?}"
        )));
    }
    if entry
        .split('/')
        .any(|seg| seg.is_empty() || seg == "." || seg == "..")
    {
        return Err(DeliveryError::InvalidInput(format!(
            "pack entry must be a normalized relative path without '.' or '..': {entry:?}"
        )));
    }
    Ok(())
}

/// 校验子应用 Capability ACL 权限标识（如 `"auth.profile_readonly"`、`"storage.scoped"`）。
pub fn validate_permission(permission: &str) -> Result<(), DeliveryError> {
    if permission.is_empty() || permission.len() > 128 {
        return Err(DeliveryError::InvalidInput(
            "pack permission must be 1..=128 bytes".to_owned(),
        ));
    }
    if !permission
        .bytes()
        .all(|b| b.is_ascii_alphanumeric() || matches!(b, b'.' | b'_' | b'-' | b':'))
    {
        return Err(DeliveryError::InvalidInput(format!(
            "pack permission contains invalid characters: {permission:?}"
        )));
    }
    Ok(())
}

/// 校验底座或差分补丁资产 URL（非空且不含控制字符）。
pub(crate) fn validate_asset_url(url: &str, label: &str) -> Result<(), DeliveryError> {
    if url.trim().is_empty() || url.chars().any(char::is_control) {
        return Err(DeliveryError::InvalidInput(format!(
            "{label} must be a non-empty URL without control characters"
        )));
    }
    Ok(())
}

fn validate_segment(value: &str, label: &str, max_len: usize) -> Result<(), DeliveryError> {
    if value.is_empty() || value.len() > max_len {
        return Err(DeliveryError::InvalidInput(format!(
            "{label} must be 1..={max_len} bytes"
        )));
    }
    if value == "." || value == ".." {
        return Err(DeliveryError::InvalidInput(format!(
            "{label} must not be '.' or '..'"
        )));
    }
    if value
        .chars()
        .any(|c| matches!(c, '/' | '\\' | ':' | '\0') || c.is_control() || c.is_whitespace())
    {
        return Err(DeliveryError::InvalidInput(format!(
            "{label} contains forbidden path characters: {value:?}"
        )));
    }
    Ok(())
}
