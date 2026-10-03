//! TOTP 密钥的落库加密。数据库泄露时第二因素不随之泄露；AAD 绑定用户 id，
//! 密文被挪到另一个账户的行里也解不开。

use super::random_bytes;
use aes_gcm::aead::{Aead, KeyInit, Nonce, Payload};
use aes_gcm::Aes256Gcm;
use std::fmt;

const NONCE_BYTES: usize = 12;

/// AES-256-GCM 密钥。所有进程必须用同一把：一个进程写入的密钥另一个进程要能解开。
#[derive(Clone)]
pub struct TotpKey(Aes256Gcm);

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct InvalidTotpKey;

impl fmt::Display for InvalidTotpKey {
    fn fmt(&self, formatter: &mut fmt::Formatter<'_>) -> fmt::Result {
        formatter.write_str("TOTP key must be 64 hexadecimal characters")
    }
}

impl std::error::Error for InvalidTotpKey {}

impl fmt::Debug for TotpKey {
    fn fmt(&self, formatter: &mut fmt::Formatter<'_>) -> fmt::Result {
        formatter.write_str("TotpKey([redacted])")
    }
}

impl TotpKey {
    pub fn new(key: [u8; 32]) -> Self {
        Self(Aes256Gcm::new(&key.into()))
    }

    /// `key` 是 64 个十六进制字符（32 字节）。
    pub fn from_hex(key: &str) -> Result<Self, InvalidTotpKey> {
        let mut bytes = [0; 32];
        const_hex::decode_to_slice(key, &mut bytes).map_err(|_| InvalidTotpKey)?;
        Ok(Self::new(bytes))
    }

    /// 输出 hex(nonce || ciphertext)，nonce 每次随机生成；取不到系统随机数时返回 `None`。
    pub(super) fn seal(&self, user: i64, plaintext: &[u8]) -> Option<String> {
        let nonce_bytes = random_bytes::<NONCE_BYTES>()?;
        let nonce = Nonce::<Aes256Gcm>::from(nonce_bytes);
        let aad = associated_data(user);
        let payload = Payload {
            msg: plaintext,
            aad: aad.as_bytes(),
        };
        let ciphertext = self.0.encrypt(&nonce, payload).ok()?;
        let mut sealed = nonce_bytes.to_vec();
        sealed.extend(ciphertext);
        Some(const_hex::encode(sealed))
    }

    /// 格式不对、密钥不对或 AAD 不符时返回 `None`。
    pub(super) fn open(&self, user: i64, sealed: &str) -> Option<Vec<u8>> {
        let bytes = const_hex::decode(sealed).ok()?;
        if bytes.len() <= NONCE_BYTES {
            return None;
        }
        let (nonce, ciphertext) = bytes.split_at(NONCE_BYTES);
        let nonce = Nonce::<Aes256Gcm>::try_from(nonce).ok()?;
        let aad = associated_data(user);
        let payload = Payload {
            msg: ciphertext,
            aad: aad.as_bytes(),
        };
        self.0.decrypt(&nonce, payload).ok()
    }
}

fn associated_data(user: i64) -> String {
    format!("kxed-fly:totp:{user}")
}

#[cfg(test)]
mod tests {
    use super::*;

    const KEY: &str = "000102030405060708090a0b0c0d0e0f101112131415161718191a1b1c1d1e1f";

    #[test]
    fn sealed_secrets_open_only_for_the_same_user_and_bytes() {
        let key = TotpKey::from_hex(KEY).unwrap();
        let sealed = key.seal(1001, b"totp-secret").unwrap();
        assert_eq!(key.open(1001, &sealed).unwrap(), b"totp-secret");
        assert_ne!(sealed, key.seal(1001, b"totp-secret").unwrap());
        assert_eq!(key.open(1002, &sealed), None);
        let mut tampered = const_hex::decode(&sealed).unwrap();
        let last = tampered.len() - 1;
        tampered[last] ^= 1;
        assert_eq!(key.open(1001, &const_hex::encode(tampered)), None);
        assert_eq!(key.open(1001, "zz"), None);
    }

    #[test]
    fn keys_must_be_64_hex_characters() {
        assert!(TotpKey::from_hex(&KEY[..62]).is_err());
        assert!(TotpKey::from_hex(&KEY.replace('0', "g")).is_err());
        assert!(TotpKey::from_hex(KEY).is_ok());
    }
}
