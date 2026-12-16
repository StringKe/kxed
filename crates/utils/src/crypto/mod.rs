//! 最小对称密码学原语（`crypto` feature）：安全随机、常量时间比对、SHA-256、HMAC-SHA256、HKDF-SHA256 与 AES-256-GCM。

pub use zeroize::Zeroizing;

use aes_gcm::aead::{Aead, KeyInit as AeadKeyInit, Payload};
use aes_gcm::{Aes256Gcm, Nonce};
use hkdf::Hkdf;
use hmac::{Hmac, KeyInit as MacKeyInit, Mac};
use sha2::{Digest, Sha256};
use std::fmt;
use std::io;
use subtle::ConstantTimeEq;

type HmacSha256 = Hmac<Sha256>;

/// AES-256 密钥字节长度。
pub const AES256_KEY_BYTES: usize = 32;
/// AES-GCM 标准 Nonce 字节长度（96 位）。
pub const AES_GCM_NONCE_BYTES: usize = 12;

/// 密码学原语执行错误。
#[derive(Clone, Debug, PartialEq, Eq)]
#[non_exhaustive]
pub enum CipherError {
    /// 系统安全随机源不可用。
    RandomUnavailable(String),
    /// 密钥长度不符合算法要求。
    InvalidKeyLength { expected: usize, actual: usize },
    /// AEAD Nonce 长度不符合算法要求。
    InvalidNonceLength { expected: usize, actual: usize },
    /// 派生输出长度超出算法上限。
    InvalidOutputLength { requested: usize },
    /// 加密失败。
    EncryptFailed,
    /// 解密失败或认证标签不匹配。
    DecryptFailed,
    /// MAC 校验不通过。
    VerifyFailed,
}

impl fmt::Display for CipherError {
    fn fmt(&self, formatter: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            Self::RandomUnavailable(reason) => {
                write!(formatter, "system csprng unavailable: {reason}")
            }
            Self::InvalidKeyLength { expected, actual } => {
                write!(
                    formatter,
                    "invalid key length: expected {expected} bytes, got {actual}"
                )
            }
            Self::InvalidNonceLength { expected, actual } => {
                write!(
                    formatter,
                    "invalid nonce length: expected {expected} bytes, got {actual}"
                )
            }
            Self::InvalidOutputLength { requested } => {
                write!(
                    formatter,
                    "invalid derived output length: {requested} bytes"
                )
            }
            Self::EncryptFailed => write!(formatter, "encryption failed"),
            Self::DecryptFailed => write!(formatter, "decryption or authentication failed"),
            Self::VerifyFailed => write!(formatter, "signature or mac verification failed"),
        }
    }
}

impl std::error::Error for CipherError {}

/// 从操作系统 CSPRNG 生成指定长度的安全随机字节。
pub fn random_bytes(len: usize) -> Result<Vec<u8>, CipherError> {
    let mut output = vec![0u8; len];
    fill_random_bytes(&mut output)?;
    Ok(output)
}

/// 用操作系统 CSPRNG 填满调用方提供的字节缓冲区。
pub fn fill_random_bytes(dest: &mut [u8]) -> Result<(), CipherError> {
    if dest.is_empty() {
        return Ok(());
    }
    getrandom::fill(dest).map_err(|error| CipherError::RandomUnavailable(error.to_string()))
}

/// 常量时间字节切片等值比对，防止计时侧信道泄露摘要或密钥前缀。
pub fn is_constant_time_eq(left: &[u8], right: &[u8]) -> bool {
    left.len() == right.len() && bool::from(left.ct_eq(right))
}

/// 计算数据的 32 字节 SHA-256 摘要。
pub fn sha256_bytes(data: &[u8]) -> [u8; 32] {
    let mut hasher = Sha256::new();
    hasher.update(data);
    hasher.finalize().into()
}

/// 计算数据的 64 字符小写十六进制 SHA-256 摘要。
pub fn sha256_hex(data: &[u8]) -> String {
    const_hex::encode(sha256_bytes(data))
}

/// 流式 SHA-256 摘要计算器：适合大文件上传、分片传输等无法一次性读入内存的场景。
#[derive(Clone)]
pub struct Sha256Hasher {
    inner: Sha256,
}

impl Sha256Hasher {
    /// 创建初始状态的流式 SHA-256 哈希器。
    pub fn new() -> Self {
        Self {
            inner: Sha256::new(),
        }
    }

    /// 喂入一段数据块。
    pub fn update(&mut self, data: &[u8]) {
        self.inner.update(data);
    }

    /// 完成计算并返回 32 字节 SHA-256 摘要。
    pub fn finalize(self) -> [u8; 32] {
        self.inner.finalize().into()
    }

    /// 完成计算并返回 64 字符小写十六进制 SHA-256 摘要。
    pub fn finalize_hex(self) -> String {
        const_hex::encode(self.finalize())
    }

    /// 取出当前 32 字节 SHA-256 摘要并将哈希器重置为初始状态，便于复用。
    pub fn finalize_reset(&mut self) -> [u8; 32] {
        self.inner.finalize_reset().into()
    }

    /// 取出当前 64 字符小写十六进制 SHA-256 摘要并将哈希器重置为初始状态。
    pub fn finalize_hex_reset(&mut self) -> String {
        const_hex::encode(self.finalize_reset())
    }
}

impl Default for Sha256Hasher {
    fn default() -> Self {
        Self::new()
    }
}

impl fmt::Debug for Sha256Hasher {
    fn fmt(&self, formatter: &mut fmt::Formatter<'_>) -> fmt::Result {
        formatter.write_str("Sha256Hasher(..)")
    }
}

impl io::Write for Sha256Hasher {
    fn write(&mut self, buf: &[u8]) -> io::Result<usize> {
        self.update(buf);
        Ok(buf.len())
    }

    fn flush(&mut self) -> io::Result<()> {
        Ok(())
    }
}

/// 计算 HMAC-SHA256 32 字节认证标签。
pub fn hmac_sha256(key: &[u8], data: &[u8]) -> [u8; 32] {
    let mut mac = <HmacSha256 as MacKeyInit>::new_from_slice(key)
        .expect("HMAC-SHA256 accepts keys of arbitrary length");
    mac.update(data);
    mac.finalize().into_bytes().into()
}

/// 计算 HMAC-SHA256 的 64 字符小写十六进制字符串。
pub fn hmac_sha256_hex(key: &[u8], data: &[u8]) -> String {
    const_hex::encode(hmac_sha256(key, data))
}

/// 以常量时间校验 HMAC-SHA256 原始标签字节，不匹配时返回 `CipherError::VerifyFailed`。
pub fn verify_hmac_sha256(key: &[u8], data: &[u8], expected_tag: &[u8]) -> Result<(), CipherError> {
    if matches_hmac_sha256(key, data, expected_tag) {
        Ok(())
    } else {
        Err(CipherError::VerifyFailed)
    }
}

/// 以常量时间判断 HMAC-SHA256 原始标签是否匹配。
pub fn matches_hmac_sha256(key: &[u8], data: &[u8], expected_tag: &[u8]) -> bool {
    let computed = hmac_sha256(key, data);
    is_constant_time_eq(&computed, expected_tag)
}

/// 执行 RFC 5869 HKDF-SHA256 密钥派生，返回 `Zeroizing` 包装的派生字节（最长 255 * 32 字节）。
pub fn hkdf_sha256(
    ikm: &[u8],
    salt: Option<&[u8]>,
    info: &[u8],
    output_len: usize,
) -> Result<Zeroizing<Vec<u8>>, CipherError> {
    let hkdf = Hkdf::<Sha256>::new(salt, ikm);
    let mut derived = Zeroizing::new(vec![0u8; output_len]);
    hkdf.expand(info, &mut derived)
        .map_err(|_| CipherError::InvalidOutputLength {
            requested: output_len,
        })?;
    Ok(derived)
}

/// 使用调用方显式提供的 12 字节唯一 Nonce 执行 AES-256-GCM 认证加密（支持附加认证数据 AAD）。
pub fn aes256_gcm_encrypt(
    key: &[u8],
    nonce: &[u8],
    plaintext: &[u8],
    aad: &[u8],
) -> Result<Vec<u8>, CipherError> {
    if key.len() != AES256_KEY_BYTES {
        return Err(CipherError::InvalidKeyLength {
            expected: AES256_KEY_BYTES,
            actual: key.len(),
        });
    }
    if nonce.len() != AES_GCM_NONCE_BYTES {
        return Err(CipherError::InvalidNonceLength {
            expected: AES_GCM_NONCE_BYTES,
            actual: nonce.len(),
        });
    }
    let cipher = Aes256Gcm::new_from_slice(key).map_err(|_| CipherError::EncryptFailed)?;
    let nonce_arr: [u8; AES_GCM_NONCE_BYTES] =
        nonce
            .try_into()
            .map_err(|_| CipherError::InvalidNonceLength {
                expected: AES_GCM_NONCE_BYTES,
                actual: nonce.len(),
            })?;
    cipher
        .encrypt(
            &Nonce::from(nonce_arr),
            Payload {
                msg: plaintext,
                aad,
            },
        )
        .map_err(|_| CipherError::EncryptFailed)
}

/// 使用 12 字节 Nonce 与 AAD 执行 AES-256-GCM 认证解密，标签篡改或密钥错误时返回 `CipherError::DecryptFailed`。
pub fn aes256_gcm_decrypt(
    key: &[u8],
    nonce: &[u8],
    ciphertext: &[u8],
    aad: &[u8],
) -> Result<Vec<u8>, CipherError> {
    if key.len() != AES256_KEY_BYTES {
        return Err(CipherError::InvalidKeyLength {
            expected: AES256_KEY_BYTES,
            actual: key.len(),
        });
    }
    if nonce.len() != AES_GCM_NONCE_BYTES {
        return Err(CipherError::InvalidNonceLength {
            expected: AES_GCM_NONCE_BYTES,
            actual: nonce.len(),
        });
    }
    let cipher = Aes256Gcm::new_from_slice(key).map_err(|_| CipherError::DecryptFailed)?;
    let nonce_arr: [u8; AES_GCM_NONCE_BYTES] =
        nonce
            .try_into()
            .map_err(|_| CipherError::InvalidNonceLength {
                expected: AES_GCM_NONCE_BYTES,
                actual: nonce.len(),
            })?;
    cipher
        .decrypt(
            &Nonce::from(nonce_arr),
            Payload {
                msg: ciphertext,
                aad,
            },
        )
        .map_err(|_| CipherError::DecryptFailed)
}
