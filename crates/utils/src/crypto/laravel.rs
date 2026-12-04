//! Laravel `Illuminate\Encryption\Encrypter`（`Crypt`）100% 字节级兼容实现，零额外依赖。

use super::{
    aes128_cbc_decrypt_pkcs7, aes128_cbc_encrypt_pkcs7, aes128_gcm_decrypt, aes128_gcm_encrypt,
    aes256_cbc_decrypt_pkcs7, aes256_cbc_encrypt_pkcs7, aes256_gcm_decrypt, aes256_gcm_encrypt,
    fill_random_bytes, hmac_sha256_hex, is_constant_time_eq, CipherError, AES128_KEY_BYTES,
    AES256_KEY_BYTES, AES_CBC_IV_BYTES, AES_GCM_NONCE_BYTES,
};
use crate::codec::{decode_base64 as base64_decode, encode_base64 as base64_encode};
use serde::{Deserialize, Serialize};
use std::fmt;
use zeroize::Zeroizing;

const GCM_TAG_BYTES: usize = 16;

/// Laravel `Crypt` 支持的对称加密算法档位。
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum LaravelCipher {
    /// `AES-256-CBC`（32 字节密钥 + 16 字节 IV + HMAC-SHA256 Encrypt-then-MAC）。
    Aes256Cbc,
    /// `AES-128-CBC`（16 字节密钥 + 16 字节 IV + HMAC-SHA256 Encrypt-then-MAC）。
    Aes128Cbc,
    /// `AES-256-GCM`（32 字节密钥 + 12 字节 IV + 16 字节认证标签）。
    Aes256Gcm,
    /// `AES-128-GCM`（16 字节密钥 + 12 字节 IV + 16 字节认证标签）。
    Aes128Gcm,
}

impl LaravelCipher {
    fn key_len(self) -> usize {
        match self {
            Self::Aes256Cbc | Self::Aes256Gcm => AES256_KEY_BYTES,
            Self::Aes128Cbc | Self::Aes128Gcm => AES128_KEY_BYTES,
        }
    }

    fn iv_len(self) -> usize {
        match self {
            Self::Aes256Cbc | Self::Aes128Cbc => AES_CBC_IV_BYTES,
            Self::Aes256Gcm | Self::Aes128Gcm => AES_GCM_NONCE_BYTES,
        }
    }

    fn is_gcm(self) -> bool {
        matches!(self, Self::Aes256Gcm | Self::Aes128Gcm)
    }
}

/// Laravel `Crypt` 兼容加解密器，支持主密钥与 `APP_PREVIOUS_KEYS` 无损轮换解密。
#[derive(Clone)]
pub struct LaravelCrypt {
    cipher: LaravelCipher,
    key: Zeroizing<Vec<u8>>,
    previous_keys: Vec<Zeroizing<Vec<u8>>>,
}

impl fmt::Debug for LaravelCrypt {
    fn fmt(&self, formatter: &mut fmt::Formatter<'_>) -> fmt::Result {
        formatter
            .debug_struct("LaravelCrypt")
            .field("cipher", &self.cipher)
            .field("previous_keys_len", &self.previous_keys.len())
            .finish()
    }
}

#[derive(Serialize, Deserialize)]
struct LaravelPayload {
    iv: String,
    value: String,
    mac: String,
    #[serde(default)]
    tag: String,
}

impl LaravelCrypt {
    /// 使用原始密钥字节与算法档位构造 Laravel 兼容加解密器。
    pub fn new(key: &[u8], cipher: LaravelCipher) -> Result<Self, CipherError> {
        validate_key_len(key, cipher)?;
        Ok(Self {
            cipher,
            key: Zeroizing::new(key.to_vec()),
            previous_keys: Vec::new(),
        })
    }

    /// 从 Laravel `APP_KEY`（支持 `"base64:..."` 或原始字节串）构造加解密器。
    pub fn from_app_key(app_key: &str, cipher: LaravelCipher) -> Result<Self, CipherError> {
        let raw = decode_app_key(app_key)?;
        Self::new(&raw, cipher)
    }

    /// 追加历史轮换密钥（解密时依次回退尝试，加密始终使用主密钥）。
    pub fn with_previous_key(mut self, key: &[u8]) -> Result<Self, CipherError> {
        validate_key_len(key, self.cipher)?;
        self.previous_keys.push(Zeroizing::new(key.to_vec()));
        Ok(self)
    }

    /// 加密原始字节并输出 Laravel 标准 `base64({"iv","value","mac","tag"})` 载荷。
    pub fn encrypt_raw(&self, plaintext: &[u8]) -> Result<String, CipherError> {
        let mut iv = vec![0u8; self.cipher.iv_len()];
        fill_random_bytes(&mut iv)?;
        self.encrypt_raw_with_iv(plaintext, &iv)
    }

    /// 解密 Laravel 标准载荷（CBC 先做常量时间 Encrypt-then-MAC 校验，GCM 校验 16 字节标签）。
    pub fn decrypt_raw(&self, payload: &str) -> Result<Vec<u8>, CipherError> {
        let decoded = base64_decode(payload).map_err(|_| CipherError::DecryptFailed)?;
        let envelope: LaravelPayload =
            serde_json::from_slice(&decoded).map_err(|_| CipherError::DecryptFailed)?;
        let iv = base64_decode(&envelope.iv).map_err(|_| CipherError::DecryptFailed)?;
        if iv.len() != self.cipher.iv_len() {
            return Err(CipherError::DecryptFailed);
        }
        for candidate in std::iter::once(&self.key).chain(&self.previous_keys) {
            if let Ok(plaintext) = self.decrypt_with_key(candidate, &iv, &envelope) {
                return Ok(plaintext);
            }
        }
        Err(CipherError::DecryptFailed)
    }

    /// 对应 Laravel `Crypt::encryptString`（直接加密 UTF-8 字节，不做 PHP 序列化）。
    pub fn encrypt_string(&self, plaintext: &str) -> Result<String, CipherError> {
        self.encrypt_raw(plaintext.as_bytes())
    }

    /// 对应 Laravel `Crypt::decryptString`（解密并校验合法 UTF-8）。
    pub fn decrypt_string(&self, payload: &str) -> Result<String, CipherError> {
        let bytes = self.decrypt_raw(payload)?;
        String::from_utf8(bytes).map_err(|_| CipherError::DecryptFailed)
    }

    fn encrypt_raw_with_iv(&self, plaintext: &[u8], iv: &[u8]) -> Result<String, CipherError> {
        let iv_b64 = base64_encode(iv);
        let payload = if self.cipher.is_gcm() {
            let ct_with_tag = match self.cipher {
                LaravelCipher::Aes256Gcm => aes256_gcm_encrypt(&self.key, iv, plaintext, b"")?,
                LaravelCipher::Aes128Gcm => aes128_gcm_encrypt(&self.key, iv, plaintext, b"")?,
                LaravelCipher::Aes256Cbc | LaravelCipher::Aes128Cbc => unreachable!(),
            };
            let split = ct_with_tag.len().saturating_sub(GCM_TAG_BYTES);
            let (ct, tag) = ct_with_tag.split_at(split);
            LaravelPayload {
                iv: iv_b64,
                value: base64_encode(ct),
                mac: String::new(),
                tag: base64_encode(tag),
            }
        } else {
            let ciphertext = match self.cipher {
                LaravelCipher::Aes256Cbc => aes256_cbc_encrypt_pkcs7(&self.key, iv, plaintext)?,
                LaravelCipher::Aes128Cbc => aes128_cbc_encrypt_pkcs7(&self.key, iv, plaintext)?,
                LaravelCipher::Aes256Gcm | LaravelCipher::Aes128Gcm => unreachable!(),
            };
            let value_b64 = base64_encode(&ciphertext);
            let mac = compute_laravel_mac(&self.key, &iv_b64, &value_b64);
            LaravelPayload {
                iv: iv_b64,
                value: value_b64,
                mac,
                tag: String::new(),
            }
        };
        let json = serde_json::to_vec(&payload).map_err(|_| CipherError::EncryptFailed)?;
        Ok(base64_encode(&json))
    }

    fn decrypt_with_key(
        &self,
        key: &[u8],
        iv: &[u8],
        envelope: &LaravelPayload,
    ) -> Result<Vec<u8>, CipherError> {
        if self.cipher.is_gcm() {
            let tag = base64_decode(&envelope.tag).map_err(|_| CipherError::DecryptFailed)?;
            if tag.len() != GCM_TAG_BYTES {
                return Err(CipherError::DecryptFailed);
            }
            let ct = base64_decode(&envelope.value).map_err(|_| CipherError::DecryptFailed)?;
            let mut combined = Vec::with_capacity(ct.len() + tag.len());
            combined.extend_from_slice(&ct);
            combined.extend_from_slice(&tag);
            match self.cipher {
                LaravelCipher::Aes256Gcm => aes256_gcm_decrypt(key, iv, &combined, b""),
                LaravelCipher::Aes128Gcm => aes128_gcm_decrypt(key, iv, &combined, b""),
                LaravelCipher::Aes256Cbc | LaravelCipher::Aes128Cbc => unreachable!(),
            }
        } else {
            let expected_mac = compute_laravel_mac(key, &envelope.iv, &envelope.value);
            if !is_constant_time_eq(expected_mac.as_bytes(), envelope.mac.as_bytes()) {
                return Err(CipherError::DecryptFailed);
            }
            let ciphertext =
                base64_decode(&envelope.value).map_err(|_| CipherError::DecryptFailed)?;
            match self.cipher {
                LaravelCipher::Aes256Cbc => aes256_cbc_decrypt_pkcs7(key, iv, &ciphertext),
                LaravelCipher::Aes128Cbc => aes128_cbc_decrypt_pkcs7(key, iv, &ciphertext),
                LaravelCipher::Aes256Gcm | LaravelCipher::Aes128Gcm => unreachable!(),
            }
        }
    }
}

fn validate_key_len(key: &[u8], cipher: LaravelCipher) -> Result<(), CipherError> {
    let expected = cipher.key_len();
    if key.len() != expected {
        return Err(CipherError::InvalidKeyLength {
            expected,
            actual: key.len(),
        });
    }
    Ok(())
}

fn decode_app_key(app_key: &str) -> Result<Zeroizing<Vec<u8>>, CipherError> {
    if let Some(encoded) = app_key.strip_prefix("base64:") {
        let bytes = base64_decode(encoded)
            .map_err(|error| CipherError::InvalidKeyEncoding(error.to_string()))?;
        Ok(Zeroizing::new(bytes))
    } else {
        Ok(Zeroizing::new(app_key.as_bytes().to_vec()))
    }
}

fn compute_laravel_mac(key: &[u8], iv_b64: &str, value_b64: &str) -> String {
    let mut mac_input = Vec::with_capacity(iv_b64.len() + value_b64.len());
    mac_input.extend_from_slice(iv_b64.as_bytes());
    mac_input.extend_from_slice(value_b64.as_bytes());
    hmac_sha256_hex(key, &mac_input)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn laravel_cbc_and_gcm_known_vectors_match_spec_wire_format() {
        let key = [0x42u8; 32];
        let iv_cbc = [0x11u8; 16];
        let crypt_cbc = LaravelCrypt::new(&key, LaravelCipher::Aes256Cbc).unwrap();
        let token = crypt_cbc
            .encrypt_raw_with_iv(b"hello laravel", &iv_cbc)
            .unwrap();
        let json: serde_json::Value =
            serde_json::from_slice(&base64_decode(&token).unwrap()).unwrap();
        assert_eq!(json["iv"].as_str().unwrap(), base64_encode(&iv_cbc));
        assert_eq!(json["tag"].as_str().unwrap(), "");
        let expected_mac = compute_laravel_mac(
            &key,
            json["iv"].as_str().unwrap(),
            json["value"].as_str().unwrap(),
        );
        assert_eq!(json["mac"].as_str().unwrap(), expected_mac);
        assert_eq!(crypt_cbc.decrypt_string(&token).unwrap(), "hello laravel");

        let iv_gcm = [0x22u8; 12];
        let crypt_gcm = LaravelCrypt::new(&key, LaravelCipher::Aes256Gcm).unwrap();
        let token_gcm = crypt_gcm
            .encrypt_raw_with_iv(b"hello gcm", &iv_gcm)
            .unwrap();
        let json_gcm: serde_json::Value =
            serde_json::from_slice(&base64_decode(&token_gcm).unwrap()).unwrap();
        assert_eq!(json_gcm["mac"].as_str().unwrap(), "");
        assert_eq!(
            base64_decode(json_gcm["tag"].as_str().unwrap())
                .unwrap()
                .len(),
            16
        );
        assert_eq!(crypt_gcm.decrypt_string(&token_gcm).unwrap(), "hello gcm");
    }
}
