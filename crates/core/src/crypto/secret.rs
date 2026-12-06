//! 应用级敏感字段加密（AES-256-GCM + HKDF-SHA256 独立子密钥）与脱敏原语。

use super::cipher::{CryptoError, MAX_CIPHERTEXT_BYTES};
use super::key::AppKey;
use aes_gcm::aead::{Aead, KeyInit, Payload};
use aes_gcm::Aes256Gcm;
use base64::engine::general_purpose::URL_SAFE_NO_PAD;
use base64::Engine;
use hmac::{Hmac, Mac};
use secrecy::zeroize::Zeroizing;
use sha2::Sha256;

/// 应用级字段密文的版本前缀，便于识别密文版本与防误把明文当作密文解密。
pub const SECRET_CIPHERTEXT_PREFIX: &str = "kxed:v1:";

const SUBKEY_PURPOSE: &str = "kxed secret field v1";
const HKDF_SALT: &[u8] = b"kxed:secret-field:hkdf:v1";
const HKDF_INFO: &[u8] = b"kxed:secret-field:aes-256-gcm:v1";
const AAD_DOMAIN: &[u8] = b"kxed:v1:aad:";
const NONCE_BYTES: usize = 12;
const TAG_BYTES: usize = 16;
const MIN_RAW_BYTES: usize = NONCE_BYTES + TAG_BYTES;

type HmacSha256 = Hmac<Sha256>;

/// 使用 `AppKey` 经 HKDF-SHA256 派生的独立子密钥与随机 96-bit nonce 加密敏感字段，输出 `kxed:v1:<base64url>`。
pub fn encrypt_secret(key: &AppKey, plaintext: &str) -> Result<String, CryptoError> {
    encrypt_secret_with_aad(key, plaintext, b"")
}

/// 解密由 [`encrypt_secret`] 生成的 `kxed:v1:...` 密文。
pub fn decrypt_secret(key: &AppKey, ciphertext: &str) -> Result<String, CryptoError> {
    decrypt_secret_with_aad(key, ciphertext, b"")
}

/// 带附加认证数据（AAD，如表名/列/租户 ID）加密敏感字段，防跨上下文挪用密文。
pub fn encrypt_secret_with_aad(
    key: &AppKey,
    plaintext: &str,
    aad: &[u8],
) -> Result<String, CryptoError> {
    let encoded_len = ((MIN_RAW_BYTES + plaintext.len()) * 4).div_ceil(3);
    if SECRET_CIPHERTEXT_PREFIX.len() + encoded_len > MAX_CIPHERTEXT_BYTES {
        return Err(CryptoError::Encode("plaintext is too long".to_owned()));
    }
    let mut nonce = [0u8; NONCE_BYTES];
    getrandom::fill(&mut nonce).map_err(|_| CryptoError::Random)?;
    let cipher = derive_field_cipher(key);
    let bound_aad = build_aad(aad);
    let sealed = cipher
        .encrypt(
            &nonce.into(),
            Payload {
                msg: plaintext.as_bytes(),
                aad: &bound_aad,
            },
        )
        .map_err(|_| CryptoError::Encode("plaintext is too long".to_owned()))?;
    let mut raw = Vec::with_capacity(NONCE_BYTES + sealed.len());
    raw.extend_from_slice(&nonce);
    raw.extend_from_slice(&sealed);
    let mut out = String::with_capacity(SECRET_CIPHERTEXT_PREFIX.len() + encoded_len);
    out.push_str(SECRET_CIPHERTEXT_PREFIX);
    URL_SAFE_NO_PAD.encode_string(&raw, &mut out);
    Ok(out)
}

/// 使用与加密相同的 `AppKey` 与 AAD 解密 `kxed:v1:...` 密文；篡改、错 Key 或错 AAD 均返回 [`CryptoError::Invalid`]。
pub fn decrypt_secret_with_aad(
    key: &AppKey,
    ciphertext: &str,
    aad: &[u8],
) -> Result<String, CryptoError> {
    let (nonce, body) = parse_ciphertext(ciphertext)?;
    open_with_key(key, &nonce, &body, aad)
}

/// 脱敏展示敏感字符串：空串返回空串，少于 12 个字符统一返回 `***`，其余按字符边界保留前 4 后 4 位。
pub fn mask_secret(plaintext: &str) -> String {
    let trimmed = plaintext.trim();
    if trimmed.is_empty() {
        return String::new();
    }
    kxed_utils::text::mask_token(trimmed)
}

pub(super) fn decrypt_secret_with_keys<'a>(
    keys: impl IntoIterator<Item = &'a AppKey>,
    ciphertext: &str,
    aad: &[u8],
) -> Result<String, CryptoError> {
    let (nonce, body) = parse_ciphertext(ciphertext)?;
    for key in keys {
        match open_with_key(key, &nonce, &body, aad) {
            Ok(plaintext) => return Ok(plaintext),
            Err(CryptoError::Invalid) => continue,
            Err(other) => return Err(other),
        }
    }
    Err(CryptoError::Invalid)
}

fn parse_ciphertext(ciphertext: &str) -> Result<([u8; NONCE_BYTES], Vec<u8>), CryptoError> {
    if ciphertext.len() > MAX_CIPHERTEXT_BYTES {
        return Err(CryptoError::Malformed);
    }
    let Some(encoded) = ciphertext.strip_prefix(SECRET_CIPHERTEXT_PREFIX) else {
        return Err(CryptoError::Malformed);
    };
    let raw = URL_SAFE_NO_PAD
        .decode(encoded)
        .map_err(|_| CryptoError::Malformed)?;
    if raw.len() < MIN_RAW_BYTES {
        return Err(CryptoError::Malformed);
    }
    let mut nonce = [0u8; NONCE_BYTES];
    nonce.copy_from_slice(&raw[..NONCE_BYTES]);
    Ok((nonce, raw[NONCE_BYTES..].to_vec()))
}

fn open_with_key(
    key: &AppKey,
    nonce: &[u8; NONCE_BYTES],
    body: &[u8],
    aad: &[u8],
) -> Result<String, CryptoError> {
    let cipher = derive_field_cipher(key);
    let bound_aad = build_aad(aad);
    let plaintext = Zeroizing::new(
        cipher
            .decrypt(
                nonce.into(),
                Payload {
                    msg: body,
                    aad: &bound_aad,
                },
            )
            .map_err(|_| CryptoError::Invalid)?,
    );
    String::from_utf8(plaintext.to_vec()).map_err(|error| CryptoError::Decode(error.to_string()))
}

/// 按 RFC 5869 HKDF-SHA256 从 `AppKey` 独立子密钥根派生 32 字节 AES-256-GCM 密钥，中间态自动清零。
fn derive_field_cipher(key: &AppKey) -> Aes256Gcm {
    let mut ikm = Zeroizing::new([0u8; 32]);
    key.derive(SUBKEY_PURPOSE, ikm.as_mut());

    let mut extract = <HmacSha256 as hmac::KeyInit>::new_from_slice(HKDF_SALT)
        .expect("HMAC-SHA256 accepts salt of any length");
    extract.update(ikm.as_ref());
    let prk = Zeroizing::new(<[u8; 32]>::from(extract.finalize().into_bytes()));

    let mut expand = <HmacSha256 as hmac::KeyInit>::new_from_slice(prk.as_ref())
        .expect("HMAC-SHA256 accepts 32-byte PRK");
    expand.update(HKDF_INFO);
    expand.update(&[1u8]);
    let okm = Zeroizing::new(<[u8; 32]>::from(expand.finalize().into_bytes()));

    Aes256Gcm::new(&(*okm).into())
}

fn build_aad(aad: &[u8]) -> Vec<u8> {
    let mut out = Vec::with_capacity(AAD_DOMAIN.len() + 8 + aad.len());
    out.extend_from_slice(AAD_DOMAIN);
    out.extend_from_slice(&(aad.len() as u64).to_le_bytes());
    out.extend_from_slice(aad);
    out
}
