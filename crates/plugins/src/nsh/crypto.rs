use crate::nsh::NshError;
use base64::engine::general_purpose::STANDARD as BASE64;
use base64::Engine;
use ring::rand::SystemRandom;
use ring::signature::{Ed25519KeyPair, KeyPair, UnparsedPublicKey, ED25519};
use sha2::{Digest, Sha256};
use std::sync::Arc;

/// Ed25519 更新清单与吊销列表签名密钥（封装 `ring::signature::Ed25519KeyPair`）。
#[derive(Clone)]
pub struct NshSigningKey {
    pair: Arc<Ed25519KeyPair>,
}

impl std::fmt::Debug for NshSigningKey {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("NshSigningKey")
            .field("public_key", &self.public_key_base64())
            .finish()
    }
}

impl NshSigningKey {
    /// 生成新的随机 Ed25519 密钥对（用于开发与测试）。
    pub fn generate() -> Result<Self, NshError> {
        let rng = SystemRandom::new();
        let pkcs8 = Ed25519KeyPair::generate_pkcs8(&rng)
            .map_err(|_| NshError::Crypto("failed to generate Ed25519 key pair".to_owned()))?;
        Self::from_pkcs8(pkcs8.as_ref())
    }

    /// 从 PKCS#8 DER 字节加载 Ed25519 密钥对。
    pub fn from_pkcs8(pkcs8: &[u8]) -> Result<Self, NshError> {
        let pair = Ed25519KeyPair::from_pkcs8_maybe_unchecked(pkcs8)
            .map_err(|_| NshError::Crypto("invalid Ed25519 PKCS#8 private key".to_owned()))?;
        Ok(Self {
            pair: Arc::new(pair),
        })
    }

    /// 从 32 字节原始 Ed25519 私钥种子加载密钥对。
    pub fn from_seed(seed: &[u8]) -> Result<Self, NshError> {
        if seed.len() != 32 {
            return Err(NshError::Crypto(format!(
                "Ed25519 seed must be exactly 32 bytes, got {}",
                seed.len()
            )));
        }
        let pair = Ed25519KeyPair::from_seed_unchecked(seed)
            .map_err(|_| NshError::Crypto("invalid Ed25519 32-byte seed".to_owned()))?;
        Ok(Self {
            pair: Arc::new(pair),
        })
    }

    /// 从 Base64 编码的 32 字节种子或 PKCS#8 DER 加载密钥对。
    pub fn from_base64(encoded: &str) -> Result<Self, NshError> {
        let bytes = BASE64
            .decode(encoded.trim())
            .map_err(|err| NshError::Crypto(format!("invalid base64 signing key: {err}")))?;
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

    /// 返回 Base64 编码的 32 字节公钥（可直接写入 `nsh.json` 的 `updater.publicKey`）。
    pub fn public_key_base64(&self) -> String {
        BASE64.encode(self.public_key_bytes())
    }

    /// 对原始载荷（如 `latest.json` 字节）生成 Base64 编码的 Ed25519 分离签名（`latest.json.sig`）。
    pub fn sign_base64(&self, payload: &[u8]) -> String {
        let sig = self.pair.sign(payload);
        BASE64.encode(sig.as_ref())
    }
}

/// 校验 Base64 编码的 Ed25519 公钥与分离签名是否匹配载荷字节。
pub fn verify_ed25519_signature(
    public_key_base64: &str,
    payload: &[u8],
    signature_base64: &str,
) -> Result<(), NshError> {
    let pub_bytes = BASE64
        .decode(public_key_base64.trim())
        .map_err(|err| NshError::Crypto(format!("invalid base64 public key: {err}")))?;
    let sig_bytes = BASE64
        .decode(signature_base64.trim())
        .map_err(|err| NshError::Crypto(format!("invalid base64 signature: {err}")))?;
    let verifier = UnparsedPublicKey::new(&ED25519, &pub_bytes);
    verifier
        .verify(payload, &sig_bytes)
        .map_err(|_| NshError::Crypto("Ed25519 signature verification failed".to_owned()))
}

/// 计算字节流的小写 64 位十六进制 SHA-256 摘要（与 `nsh verify` / `nsh revoke --package` 口径一致）。
pub fn sha256_hex(bytes: &[u8]) -> String {
    let digest = Sha256::digest(bytes);
    const_hex::encode(digest)
}

/// 按 NSH 设备侧规则校验 `app_id`：必须为单个安全路径段（非空、非 `.` / `..`、不含 `/`、`\`、`:`、NUL 或控制字符，长度 <= 128）。
pub fn validate_app_id(app_id: &str) -> Result<(), NshError> {
    validate_segment(app_id, "app_id", 128)
}

/// 校验更新渠道名（如 `stable`、`beta`、`canary`）。
pub fn validate_channel(channel: &str) -> Result<(), NshError> {
    validate_segment(channel, "channel", 64)
}

/// 校验发布资产文件名（如 `com.example.app-12.nshpkg`、`MyApp-1.2.0-macos-aarch64.tar.gz`）。
pub fn validate_asset_file_name(file_name: &str) -> Result<(), NshError> {
    validate_segment(file_name, "file_name", 191)
}

fn validate_segment(value: &str, label: &str, max_len: usize) -> Result<(), NshError> {
    if value.is_empty() || value.len() > max_len {
        return Err(NshError::InvalidInput(format!(
            "{label} must be 1..={max_len} bytes"
        )));
    }
    if value == "." || value == ".." {
        return Err(NshError::InvalidInput(format!(
            "{label} must not be '.' or '..'"
        )));
    }
    if value
        .chars()
        .any(|c| matches!(c, '/' | '\\' | ':' | '\0') || c.is_control() || c.is_whitespace())
    {
        return Err(NshError::InvalidInput(format!(
            "{label} contains forbidden path characters: {value:?}"
        )));
    }
    Ok(())
}
