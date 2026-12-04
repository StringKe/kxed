//! 密码学基础工具（`crypto` feature）：安全随机、常量时间比对、摘要、HMAC、HKDF、AEAD、Laravel/Fernet 兼容与可选后量子/RSA。

mod aead;
mod digest;
mod fernet;
mod laravel;
#[cfg(feature = "crypto-pq")]
#[cfg_attr(docsrs, doc(cfg(feature = "crypto-pq")))]
pub mod pq;
#[cfg(feature = "crypto-rsa")]
#[cfg_attr(docsrs, doc(cfg(feature = "crypto-rsa")))]
mod rsa_cipher;
mod symmetric;

pub use aead::{
    aes128_gcm_decrypt, aes128_gcm_encrypt, aes128_gcm_open, aes128_gcm_seal,
    chacha20_poly1305_decrypt, chacha20_poly1305_encrypt, chacha20_poly1305_open,
    chacha20_poly1305_seal, xchacha20_poly1305_decrypt, xchacha20_poly1305_encrypt,
    xchacha20_poly1305_open, xchacha20_poly1305_seal, CHACHA20_KEY_BYTES, CHACHA20_NONCE_BYTES,
    XCHACHA20_NONCE_BYTES,
};
pub use digest::{
    hkdf_sha512, hmac_sha384, hmac_sha384_hex, hmac_sha512, hmac_sha512_hex, legacy_hmac_sha1,
    legacy_hmac_sha1_hex, legacy_md5_bytes, legacy_md5_hex, legacy_sha1_bytes, legacy_sha1_hex,
    sha384_bytes, sha384_hex, sha512_bytes, sha512_hex, verify_hmac_sha384, verify_hmac_sha512,
    verify_legacy_hmac_sha1,
};
pub use fernet::Fernet;
pub use laravel::{LaravelCipher, LaravelCrypt};
#[cfg(feature = "crypto-pq")]
#[cfg_attr(docsrs, doc(cfg(feature = "crypto-pq")))]
pub use pq::{
    pq_open, pq_seal, MlDsa65KeyPair, MlDsa65Signature, MlDsa65VerifyingKey, MlKem768Ciphertext,
    MlKem768DecapsulationKey, MlKem768EncapsulationKey, MlKem768KeyPair, MlKem768SharedSecret,
};
#[cfg(feature = "crypto-rsa")]
#[cfg_attr(docsrs, doc(cfg(feature = "crypto-rsa")))]
pub use rsa_cipher::{RsaPrivateKey, RsaPublicKey, RSA_MIN_KEY_BITS};
pub use symmetric::{
    aes128_cbc_decrypt_pkcs7, aes128_cbc_encrypt_pkcs7, aes256_cbc_decrypt_pkcs7,
    aes256_cbc_encrypt_pkcs7, aes256_gcm_decrypt, aes256_gcm_encrypt, aes256_gcm_open,
    aes256_gcm_seal, AES128_KEY_BYTES, AES256_KEY_BYTES, AES_CBC_IV_BYTES, AES_GCM_NONCE_BYTES,
};
pub use zeroize::Zeroizing;

use hkdf::Hkdf;
use hmac::{Hmac, KeyInit, Mac};
use sha2::{Digest, Sha256};
use std::fmt;
use subtle::ConstantTimeEq;

type HmacSha256 = Hmac<Sha256>;

/// 密码学原语执行错误。
#[derive(Clone, Debug, PartialEq, Eq)]
#[non_exhaustive]
pub enum CipherError {
    /// 系统安全随机源不可用。
    RandomUnavailable(String),
    /// 密钥长度不符合算法要求。
    InvalidKeyLength { expected: usize, actual: usize },
    /// 非对称密钥位长低于安全基线（如 RSA 小于 2048 位）。
    KeyTooWeak { min_bits: usize, actual_bits: usize },
    /// 签名上下文长度超出算法上限（如 ML-DSA 超过 255 字节）。
    InvalidContextLength { max: usize, actual: usize },
    /// AEAD Nonce 长度不符合算法要求。
    InvalidNonceLength { expected: usize, actual: usize },
    /// 分组密码 IV 长度不符合算法要求。
    InvalidIvLength { expected: usize, actual: usize },
    /// 派生输出长度超出算法上限。
    InvalidOutputLength { requested: usize },
    /// 密文短于协议所需的最小头或认证标签长度。
    CiphertextTooShort,
    /// 加密失败。
    EncryptFailed,
    /// 解密失败或认证标签不匹配。
    DecryptFailed,
    /// 签名或 MAC 校验不通过。
    VerifyFailed,
    /// PEM 或 DER 密钥解析失败。
    InvalidKeyEncoding(String),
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
            Self::KeyTooWeak {
                min_bits,
                actual_bits,
            } => {
                write!(
                    formatter,
                    "key bit length {actual_bits} is below minimum {min_bits} bits"
                )
            }
            Self::InvalidContextLength { max, actual } => {
                write!(
                    formatter,
                    "invalid context length: at most {max} bytes, got {actual}"
                )
            }
            Self::InvalidNonceLength { expected, actual } => {
                write!(
                    formatter,
                    "invalid nonce length: expected {expected} bytes, got {actual}"
                )
            }
            Self::InvalidIvLength { expected, actual } => {
                write!(
                    formatter,
                    "invalid iv length: expected {expected} bytes, got {actual}"
                )
            }
            Self::InvalidOutputLength { requested } => {
                write!(
                    formatter,
                    "invalid derived output length: {requested} bytes"
                )
            }
            Self::CiphertextTooShort => {
                write!(formatter, "ciphertext is shorter than required header")
            }
            Self::EncryptFailed => write!(formatter, "encryption failed"),
            Self::DecryptFailed => write!(formatter, "decryption or authentication failed"),
            Self::VerifyFailed => write!(formatter, "signature or mac verification failed"),
            Self::InvalidKeyEncoding(reason) => write!(formatter, "invalid key encoding: {reason}"),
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

/// 计算数据的 32 字节 BLAKE3 摘要。
pub fn blake3_bytes(data: &[u8]) -> [u8; 32] {
    *blake3::hash(data).as_bytes()
}

/// 计算数据的 64 字符小写十六进制 BLAKE3 摘要。
pub fn blake3_hex(data: &[u8]) -> String {
    blake3::hash(data).to_hex().to_string()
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

/// 计算 HMAC-SHA256 32 字节认证标签。
pub fn hmac_sha256(key: &[u8], data: &[u8]) -> [u8; 32] {
    let mut mac = <HmacSha256 as KeyInit>::new_from_slice(key)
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
