//! 跨生态摘要、HMAC 与 KDF：SHA-384/512、HMAC-SHA384/512、HKDF-SHA512 及显式标记的遗留 SHA-1/MD5 互操作函数。

use super::{is_constant_time_eq, CipherError};
use hkdf::Hkdf;
use hmac::{Hmac, KeyInit, Mac};
use md5::Md5;
use sha1::Sha1;
use sha2::{Digest, Sha384, Sha512};
use zeroize::Zeroizing;

type HmacSha384 = Hmac<Sha384>;
type HmacSha512 = Hmac<Sha512>;
type HmacSha1 = Hmac<Sha1>;

/// 计算数据的 48 字节 SHA-384 摘要。
pub fn sha384_bytes(data: &[u8]) -> [u8; 48] {
    let mut hasher = Sha384::new();
    hasher.update(data);
    hasher.finalize().into()
}

/// 计算数据的 96 字符小写十六进制 SHA-384 摘要。
pub fn sha384_hex(data: &[u8]) -> String {
    const_hex::encode(sha384_bytes(data))
}

/// 计算数据的 64 字节 SHA-512 摘要。
pub fn sha512_bytes(data: &[u8]) -> [u8; 64] {
    let mut hasher = Sha512::new();
    hasher.update(data);
    hasher.finalize().into()
}

/// 计算数据的 128 字符小写十六进制 SHA-512 摘要。
pub fn sha512_hex(data: &[u8]) -> String {
    const_hex::encode(sha512_bytes(data))
}

/// 计算 HMAC-SHA384 48 字节认证标签。
pub fn hmac_sha384(key: &[u8], data: &[u8]) -> [u8; 48] {
    let mut mac = <HmacSha384 as KeyInit>::new_from_slice(key)
        .expect("HMAC-SHA384 accepts keys of arbitrary length");
    mac.update(data);
    mac.finalize().into_bytes().into()
}

/// 计算 HMAC-SHA384 的 96 字符小写十六进制字符串。
pub fn hmac_sha384_hex(key: &[u8], data: &[u8]) -> String {
    const_hex::encode(hmac_sha384(key, data))
}

/// 以常量时间校验 HMAC-SHA384 原始标签字节，不匹配返回 `CipherError::VerifyFailed`。
pub fn verify_hmac_sha384(key: &[u8], data: &[u8], expected_tag: &[u8]) -> Result<(), CipherError> {
    let computed = hmac_sha384(key, data);
    if is_constant_time_eq(&computed, expected_tag) {
        Ok(())
    } else {
        Err(CipherError::VerifyFailed)
    }
}

/// 计算 HMAC-SHA512 64 字节认证标签。
pub fn hmac_sha512(key: &[u8], data: &[u8]) -> [u8; 64] {
    let mut mac = <HmacSha512 as KeyInit>::new_from_slice(key)
        .expect("HMAC-SHA512 accepts keys of arbitrary length");
    mac.update(data);
    mac.finalize().into_bytes().into()
}

/// 计算 HMAC-SHA512 的 128 字符小写十六进制字符串。
pub fn hmac_sha512_hex(key: &[u8], data: &[u8]) -> String {
    const_hex::encode(hmac_sha512(key, data))
}

/// 以常量时间校验 HMAC-SHA512 原始标签字节，不匹配返回 `CipherError::VerifyFailed`。
pub fn verify_hmac_sha512(key: &[u8], data: &[u8], expected_tag: &[u8]) -> Result<(), CipherError> {
    let computed = hmac_sha512(key, data);
    if is_constant_time_eq(&computed, expected_tag) {
        Ok(())
    } else {
        Err(CipherError::VerifyFailed)
    }
}

/// 执行 RFC 5869 HKDF-SHA512 密钥派生，返回 `Zeroizing` 包装的派生字节（最长 255 * 64 字节）。
pub fn hkdf_sha512(
    ikm: &[u8],
    salt: Option<&[u8]>,
    info: &[u8],
    output_len: usize,
) -> Result<Zeroizing<Vec<u8>>, CipherError> {
    let hkdf = Hkdf::<Sha512>::new(salt, ikm);
    let mut derived = Zeroizing::new(vec![0u8; output_len]);
    hkdf.expand(info, &mut derived)
        .map_err(|_| CipherError::InvalidOutputLength {
            requested: output_len,
        })?;
    Ok(derived)
}

/// 计算 20 字节 SHA-1 摘要（仅用于外部遗留协议互操作，严禁用于密码存储、完整性校验或新安全协议）。
pub fn legacy_sha1_bytes(data: &[u8]) -> [u8; 20] {
    let mut hasher = Sha1::new();
    hasher.update(data);
    hasher.finalize().into()
}

/// 计算 40 字符小写十六进制 SHA-1 摘要（仅用于外部遗留协议互操作，严禁用于密码或新安全协议）。
pub fn legacy_sha1_hex(data: &[u8]) -> String {
    const_hex::encode(legacy_sha1_bytes(data))
}

/// 计算 20 字节 HMAC-SHA1 标签（仅用于 OAuth1 / TOTP / 旧支付回调等遗留互操作，严禁用于新安全协议）。
pub fn legacy_hmac_sha1(key: &[u8], data: &[u8]) -> [u8; 20] {
    let mut mac = <HmacSha1 as KeyInit>::new_from_slice(key)
        .expect("HMAC-SHA1 accepts keys of arbitrary length");
    mac.update(data);
    mac.finalize().into_bytes().into()
}

/// 计算 40 字符小写十六进制 HMAC-SHA1 字符串（仅用于遗留外部协议互操作，严禁用于新安全协议）。
pub fn legacy_hmac_sha1_hex(key: &[u8], data: &[u8]) -> String {
    const_hex::encode(legacy_hmac_sha1(key, data))
}

/// 以常量时间校验 HMAC-SHA1 原始标签（仅用于遗留外部协议互操作，不匹配返回 `CipherError::VerifyFailed`）。
pub fn verify_legacy_hmac_sha1(
    key: &[u8],
    data: &[u8],
    expected_tag: &[u8],
) -> Result<(), CipherError> {
    let computed = legacy_hmac_sha1(key, data);
    if is_constant_time_eq(&computed, expected_tag) {
        Ok(())
    } else {
        Err(CipherError::VerifyFailed)
    }
}

/// 计算 16 字节 MD5 摘要（仅用于 S3 `Content-MD5` 等外部遗留互操作，严禁用于密码或新安全协议）。
pub fn legacy_md5_bytes(data: &[u8]) -> [u8; 16] {
    let mut hasher = Md5::new();
    hasher.update(data);
    hasher.finalize().into()
}

/// 计算 32 字符小写十六进制 MD5 摘要（仅用于 S3 `Content-MD5` 等遗留互操作，严禁用于密码或新安全协议）。
pub fn legacy_md5_hex(data: &[u8]) -> String {
    const_hex::encode(legacy_md5_bytes(data))
}
