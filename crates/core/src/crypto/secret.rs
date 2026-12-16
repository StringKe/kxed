//! 应用级敏感字段加密（AES-256-GCM + HKDF-SHA256 独立子密钥）与脱敏原语，底层复用 `kxed-utils::crypto`。

use super::cipher::{CryptoError, MAX_CIPHERTEXT_BYTES};
use super::key::{AppKey, AppKeyRing};
use base64::engine::general_purpose::URL_SAFE_NO_PAD;
use base64::Engine;
use kxed_utils::crypto::{
    aes256_gcm_decrypt, aes256_gcm_encrypt, fill_random_bytes, hkdf_sha256, AES256_KEY_BYTES,
    AES_GCM_NONCE_BYTES,
};
use secrecy::zeroize::Zeroizing;

/// 应用级字段密文的版本前缀，便于识别密文版本与防误把明文当作密文解密。
pub const SECRET_CIPHERTEXT_PREFIX: &str = "kxed:v1:";

const SUBKEY_PURPOSE: &str = "kxed secret field v1";
const HKDF_SALT: &[u8] = b"kxed:secret-field:hkdf:v1";
const HKDF_INFO: &[u8] = b"kxed:secret-field:aes-256-gcm:v1";
const AAD_DOMAIN: &[u8] = b"kxed:v1:aad:";
const TAG_BYTES: usize = 16;
const MIN_RAW_BYTES: usize = AES_GCM_NONCE_BYTES + TAG_BYTES;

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
    let mut nonce = [0u8; AES_GCM_NONCE_BYTES];
    fill_random_bytes(&mut nonce).map_err(|_| CryptoError::Random)?;
    let field_key = derive_field_key(key);
    let bound_aad = build_aad(aad);
    let sealed = aes256_gcm_encrypt(field_key.as_ref(), &nonce, plaintext.as_bytes(), &bound_aad)
        .map_err(|_| CryptoError::Encode("plaintext is too long".to_owned()))?;
    let mut raw = Vec::with_capacity(AES_GCM_NONCE_BYTES + sealed.len());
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

/// 判断字符串是否带有 `kxed:v1:` 应用级敏感字段密文前缀。
pub fn is_encrypted_secret(value: &str) -> bool {
    value.starts_with(SECRET_CIPHERTEXT_PREFIX)
}

/// 脱敏展示敏感字符串：空串返回空串，少于 12 个字符统一返回 `***`，其余按字符边界保留前 4 后 4 位。
pub fn mask_secret(plaintext: &str) -> String {
    let trimmed = plaintext.trim();
    if trimmed.is_empty() {
        return String::new();
    }
    kxed_utils::text::mask_token(trimmed)
}

impl AppKeyRing {
    /// 使用当前主密钥加密敏感字段，输出 `kxed:v1:<base64url>`。
    pub fn encrypt_secret(&self, plaintext: &str) -> Result<String, CryptoError> {
        encrypt_secret(self.current(), plaintext)
    }

    /// 使用当前主密钥与附加认证数据（AAD）加密敏感字段，输出 `kxed:v1:<base64url>`。
    pub fn encrypt_secret_with_aad(
        &self,
        plaintext: &str,
        aad: &[u8],
    ) -> Result<String, CryptoError> {
        encrypt_secret_with_aad(self.current(), plaintext, aad)
    }

    /// 使用当前主密钥加密敏感字段，若输入已带 `kxed:v1:` 密文前缀则拒绝，防止二次加密。
    pub fn encrypt_secret_once(&self, plaintext: &str) -> Result<String, CryptoError> {
        self.encrypt_secret_once_with_aad(plaintext, b"")
    }

    /// 带 AAD 使用当前主密钥加密敏感字段，若输入已带 `kxed:v1:` 密文前缀则拒绝，防止二次加密。
    pub fn encrypt_secret_once_with_aad(
        &self,
        plaintext: &str,
        aad: &[u8],
    ) -> Result<String, CryptoError> {
        if is_encrypted_secret(plaintext) {
            return Err(CryptoError::Encode(
                "plaintext already carries secret ciphertext prefix".to_owned(),
            ));
        }
        encrypt_secret_with_aad(self.current(), plaintext, aad)
    }

    /// 按当前主密钥 -> `app.previous_keys` 顺序轮换解密 `kxed:v1:...` 密文。
    pub fn decrypt_secret(&self, ciphertext: &str) -> Result<String, CryptoError> {
        decrypt_secret_with_keys(self.all(), ciphertext, b"")
    }

    /// 带 AAD 按当前主密钥 -> `app.previous_keys` 顺序轮换解密 `kxed:v1:...` 密文。
    pub fn decrypt_secret_with_aad(
        &self,
        ciphertext: &str,
        aad: &[u8],
    ) -> Result<String, CryptoError> {
        decrypt_secret_with_keys(self.all(), ciphertext, aad)
    }

    /// 兼容历史明文的轮换解密：若输入不带 `kxed:v1:` 前缀则原样返回明文，带前缀则按主备密钥轮换解密。
    pub fn decrypt_secret_or_plaintext(&self, stored: &str) -> Result<String, CryptoError> {
        self.decrypt_secret_or_plaintext_with_aad(stored, b"")
    }

    /// 带 AAD 且兼容历史明文的轮换解密：无 `kxed:v1:` 前缀时原样返回，带前缀则按主备密钥轮换解密。
    pub fn decrypt_secret_or_plaintext_with_aad(
        &self,
        stored: &str,
        aad: &[u8],
    ) -> Result<String, CryptoError> {
        if !is_encrypted_secret(stored) {
            return Ok(stored.to_owned());
        }
        decrypt_secret_with_keys(self.all(), stored, aad)
    }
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

fn parse_ciphertext(ciphertext: &str) -> Result<([u8; AES_GCM_NONCE_BYTES], Vec<u8>), CryptoError> {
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
    let mut nonce = [0u8; AES_GCM_NONCE_BYTES];
    nonce.copy_from_slice(&raw[..AES_GCM_NONCE_BYTES]);
    Ok((nonce, raw[AES_GCM_NONCE_BYTES..].to_vec()))
}

fn open_with_key(
    key: &AppKey,
    nonce: &[u8; AES_GCM_NONCE_BYTES],
    body: &[u8],
    aad: &[u8],
) -> Result<String, CryptoError> {
    let field_key = derive_field_key(key);
    let bound_aad = build_aad(aad);
    let plaintext = Zeroizing::new(
        aes256_gcm_decrypt(field_key.as_ref(), nonce, body, &bound_aad)
            .map_err(|_| CryptoError::Invalid)?,
    );
    String::from_utf8(plaintext.to_vec()).map_err(|error| CryptoError::Decode(error.to_string()))
}

/// 按 RFC 5869 HKDF-SHA256 从 `AppKey` 独立子密钥根派生 32 字节 AES-256-GCM 密钥，中间态自动清零。
fn derive_field_key(key: &AppKey) -> Zeroizing<Vec<u8>> {
    let mut ikm = Zeroizing::new([0u8; 32]);
    key.derive(SUBKEY_PURPOSE, ikm.as_mut());
    hkdf_sha256(ikm.as_ref(), Some(HKDF_SALT), HKDF_INFO, AES256_KEY_BYTES)
        .expect("32-byte HKDF-SHA256 output is always valid")
}

fn build_aad(aad: &[u8]) -> Vec<u8> {
    let mut out = Vec::with_capacity(AAD_DOMAIN.len() + 8 + aad.len());
    out.extend_from_slice(AAD_DOMAIN);
    out.extend_from_slice(&(aad.len() as u64).to_le_bytes());
    out.extend_from_slice(aad);
    out
}
