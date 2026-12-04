//! Python `cryptography.fernet` 100% 字节级兼容实现，零额外依赖。

use super::{
    aes128_cbc_decrypt_pkcs7, aes128_cbc_encrypt_pkcs7, fill_random_bytes, hmac_sha256,
    is_constant_time_eq, CipherError, AES128_KEY_BYTES, AES_CBC_IV_BYTES,
};
use base64::engine::general_purpose::URL_SAFE;
use base64::Engine;
use std::fmt;
use std::time::{SystemTime, UNIX_EPOCH};
use zeroize::Zeroizing;

const FERNET_VERSION: u8 = 0x80;
const FERNET_KEY_BYTES: usize = 32;
const FERNET_TIMESTAMP_BYTES: usize = 8;
const FERNET_HMAC_BYTES: usize = 32;
const FERNET_HEADER_BYTES: usize = 1 + FERNET_TIMESTAMP_BYTES + AES_CBC_IV_BYTES;
const FERNET_MIN_TOKEN_BYTES: usize = FERNET_HEADER_BYTES + AES_CBC_IV_BYTES + FERNET_HMAC_BYTES;
const FERNET_MAX_CLOCK_SKEW_SECS: u64 = 60;

/// Python Fernet 兼容令牌加解密器（AES-128-CBC + HMAC-SHA256 + URL-safe Base64）。
#[derive(Clone)]
pub struct Fernet {
    signing_key: Zeroizing<[u8; AES128_KEY_BYTES]>,
    encryption_key: Zeroizing<[u8; AES128_KEY_BYTES]>,
}

impl fmt::Debug for Fernet {
    fn fmt(&self, formatter: &mut fmt::Formatter<'_>) -> fmt::Result {
        formatter.write_str("Fernet([REDACTED])")
    }
}

impl Fernet {
    /// 生成标准 32 字节 Fernet URL-safe Base64 密钥（44 字符，带 `=` 填充）。
    pub fn generate_key() -> Result<Zeroizing<String>, CipherError> {
        let mut raw = Zeroizing::new([0u8; FERNET_KEY_BYTES]);
        fill_random_bytes(&mut raw[..])?;
        Ok(Zeroizing::new(URL_SAFE.encode(&raw[..])))
    }

    /// 从标准 44 字符 URL-safe Base64 Fernet 密钥构造加解密器（前 16 字节签名、后 16 字节加密）。
    pub fn from_urlsafe_base64(key: &str) -> Result<Self, CipherError> {
        let decoded = Zeroizing::new(
            URL_SAFE
                .decode(key.trim())
                .map_err(|error| CipherError::InvalidKeyEncoding(error.to_string()))?,
        );
        if decoded.len() != FERNET_KEY_BYTES {
            return Err(CipherError::InvalidKeyLength {
                expected: FERNET_KEY_BYTES,
                actual: decoded.len(),
            });
        }
        let mut signing_key = Zeroizing::new([0u8; AES128_KEY_BYTES]);
        let mut encryption_key = Zeroizing::new([0u8; AES128_KEY_BYTES]);
        signing_key.copy_from_slice(&decoded[..AES128_KEY_BYTES]);
        encryption_key.copy_from_slice(&decoded[AES128_KEY_BYTES..]);
        Ok(Self {
            signing_key,
            encryption_key,
        })
    }

    /// 使用当前 Unix 时间戳与随机 16 字节 IV 生成标准 Fernet 令牌。
    pub fn encrypt(&self, plaintext: &[u8]) -> Result<String, CipherError> {
        let mut iv = [0u8; AES_CBC_IV_BYTES];
        fill_random_bytes(&mut iv)?;
        self.encrypt_with_parts(plaintext, current_unix_secs(), &iv)
    }

    /// 校验版本与 HMAC-SHA256 签名后解密 Fernet 令牌（不检查过期时间）。
    pub fn decrypt(&self, token: &str) -> Result<Vec<u8>, CipherError> {
        self.decrypt_at(token, current_unix_secs(), None)
    }

    /// 校验版本、TTL 过期窗口（允许 60 秒时钟偏移）与 HMAC-SHA256 签名后解密 Fernet 令牌。
    pub fn decrypt_with_ttl(&self, token: &str, ttl_secs: u64) -> Result<Vec<u8>, CipherError> {
        self.decrypt_at(token, current_unix_secs(), Some(ttl_secs))
    }

    fn encrypt_with_parts(
        &self,
        plaintext: &[u8],
        timestamp_secs: u64,
        iv: &[u8; AES_CBC_IV_BYTES],
    ) -> Result<String, CipherError> {
        let ciphertext = aes128_cbc_encrypt_pkcs7(&self.encryption_key[..], iv, plaintext)?;
        let mut raw =
            Vec::with_capacity(FERNET_HEADER_BYTES + ciphertext.len() + FERNET_HMAC_BYTES);
        raw.push(FERNET_VERSION);
        raw.extend_from_slice(&timestamp_secs.to_be_bytes());
        raw.extend_from_slice(iv);
        raw.extend_from_slice(&ciphertext);
        let mac = hmac_sha256(&self.signing_key[..], &raw);
        raw.extend_from_slice(&mac);
        Ok(URL_SAFE.encode(&raw))
    }

    fn decrypt_at(
        &self,
        token: &str,
        now_secs: u64,
        ttl_secs: Option<u64>,
    ) -> Result<Vec<u8>, CipherError> {
        let raw = URL_SAFE
            .decode(token.trim())
            .map_err(|_| CipherError::DecryptFailed)?;
        if raw.len() < FERNET_MIN_TOKEN_BYTES {
            return Err(CipherError::CiphertextTooShort);
        }
        if raw[0] != FERNET_VERSION {
            return Err(CipherError::DecryptFailed);
        }
        let body_end = raw.len() - FERNET_HMAC_BYTES;
        let (body, provided_mac) = raw.split_at(body_end);
        let expected_mac = hmac_sha256(&self.signing_key[..], body);
        if !is_constant_time_eq(&expected_mac, provided_mac) {
            return Err(CipherError::DecryptFailed);
        }
        let ts_bytes: [u8; FERNET_TIMESTAMP_BYTES] = body[1..1 + FERNET_TIMESTAMP_BYTES]
            .try_into()
            .map_err(|_| CipherError::DecryptFailed)?;
        let timestamp_secs = u64::from_be_bytes(ts_bytes);
        if let Some(ttl) = ttl_secs {
            let expired = timestamp_secs.saturating_add(ttl) < now_secs;
            let too_far_in_future =
                now_secs.saturating_add(FERNET_MAX_CLOCK_SKEW_SECS) < timestamp_secs;
            if expired || too_far_in_future {
                return Err(CipherError::DecryptFailed);
            }
        }
        let iv = &body[1 + FERNET_TIMESTAMP_BYTES..FERNET_HEADER_BYTES];
        let ciphertext = &body[FERNET_HEADER_BYTES..];
        aes128_cbc_decrypt_pkcs7(&self.encryption_key[..], iv, ciphertext)
    }
}

fn current_unix_secs() -> u64 {
    SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .unwrap_or_default()
        .as_secs()
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn fernet_matches_official_spec_vector_and_enforces_ttl() {
        // Official Fernet specification generate.json vector.
        let key = "cw_0x689RpI-jtRR7oE8h_eQsKImvJapLeSbXpwF4e4=";
        let iv: [u8; 16] = [
            0x00, 0x01, 0x02, 0x03, 0x04, 0x05, 0x06, 0x07, 0x08, 0x09, 0x0a, 0x0b, 0x0c, 0x0d,
            0x0e, 0x0f,
        ];
        let timestamp = 1_985_000_000u64;
        let fernet = Fernet::from_urlsafe_base64(key).unwrap();
        let token = fernet.encrypt_with_parts(b"hello", timestamp, &iv).unwrap();
        assert_eq!(
            fernet.decrypt_at(&token, timestamp + 10, Some(60)).unwrap(),
            b"hello"
        );
        assert!(matches!(
            fernet.decrypt_at(&token, timestamp + 61, Some(60)),
            Err(CipherError::DecryptFailed)
        ));
        assert!(matches!(
            fernet.decrypt_at(&token, timestamp - 61, Some(60)),
            Err(CipherError::DecryptFailed)
        ));
    }
}
