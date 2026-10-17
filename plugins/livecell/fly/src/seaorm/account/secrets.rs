//! TOTP 密钥的落库加密。数据库泄露时 TOTP 密钥不随之泄露；AAD 绑定用户 id，
//! 密文被挪到另一个账户的行里也解不开。

use super::random_bytes;
use aes_gcm::aead::{Aead, KeyInit, Payload};
use aes_gcm::Aes256Gcm;
use std::fmt;

const NONCE_BYTES: usize = 12;

/// AES-256-GCM 密钥。所有进程必须用同一组：一个进程写入的密钥另一个进程要能解开。
/// 当前密钥加密，轮换前的旧密钥只用于解开旧密文。
#[derive(Clone)]
pub struct TotpKey {
    current: Aes256Gcm,
    previous: Vec<Aes256Gcm>,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
#[non_exhaustive]
pub struct TotpKeyError;

impl fmt::Display for TotpKeyError {
    fn fmt(&self, formatter: &mut fmt::Formatter<'_>) -> fmt::Result {
        formatter.write_str("TOTP key must be 64 hexadecimal characters")
    }
}

impl std::error::Error for TotpKeyError {}

impl fmt::Debug for TotpKey {
    fn fmt(&self, formatter: &mut fmt::Formatter<'_>) -> fmt::Result {
        formatter.write_str("TotpKey([redacted])")
    }
}

impl TotpKey {
    pub fn new(key: [u8; 32]) -> Self {
        Self {
            current: Aes256Gcm::new(&key.into()),
            previous: Vec::new(),
        }
    }

    /// 轮换前用过的密钥：旧密文照常解开，两步验证通过时按当前密钥重新加密写回。
    pub fn with_previous(mut self, key: [u8; 32]) -> Self {
        self.previous.push(Aes256Gcm::new(&key.into()));
        self
    }

    /// `key` 是 64 个十六进制字符（32 字节）。
    pub fn from_hex(key: &str) -> Result<Self, TotpKeyError> {
        let mut bytes = [0; 32];
        const_hex::decode_to_slice(key, &mut bytes).map_err(|_| TotpKeyError)?;
        Ok(Self::new(bytes))
    }

    /// 输出 hex(nonce || ciphertext)，nonce 每次随机生成；取不到系统随机数时返回 `None`。
    pub(super) fn seal(&self, user: i64, plaintext: &[u8]) -> Option<String> {
        let nonce_bytes = random_bytes::<NONCE_BYTES>()?;
        let aad = associated_data(user);
        let payload = Payload {
            msg: plaintext,
            aad: aad.as_bytes(),
        };
        let ciphertext = self.current.encrypt(&nonce_bytes.into(), payload).ok()?;
        let mut sealed = nonce_bytes.to_vec();
        sealed.extend(ciphertext);
        Some(const_hex::encode(sealed))
    }

    /// 依次用当前与旧密钥解开；格式不对、没有一把密钥对得上或 AAD 不符时返回 `None`。
    pub(super) fn open(&self, user: i64, sealed: &str) -> Option<Vec<u8>> {
        std::iter::once(&self.current)
            .chain(&self.previous)
            .find_map(|key| open_with(key, user, sealed))
    }

    /// 只有旧密钥解得开的密文返回按当前密钥重新加密的结果，其余返回 `None`。
    pub(super) fn reseal(&self, user: i64, sealed: &str) -> Option<String> {
        if open_with(&self.current, user, sealed).is_some() {
            return None;
        }
        let plaintext = self
            .previous
            .iter()
            .find_map(|key| open_with(key, user, sealed))?;
        self.seal(user, &plaintext)
    }
}

fn open_with(key: &Aes256Gcm, user: i64, sealed: &str) -> Option<Vec<u8>> {
    let bytes = const_hex::decode(sealed).ok()?;
    if bytes.len() <= NONCE_BYTES {
        return None;
    }
    let (nonce, ciphertext) = bytes.split_at(NONCE_BYTES);
    let nonce = <[u8; NONCE_BYTES]>::try_from(nonce).ok()?;
    let aad = associated_data(user);
    let payload = Payload {
        msg: ciphertext,
        aad: aad.as_bytes(),
    };
    key.decrypt(&nonce.into(), payload).ok()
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
    fn previous_keys_open_old_secrets_and_reseal_them_under_the_current_key() {
        let old = TotpKey::new([1; 32]);
        let sealed = old.seal(1001, b"totp-secret").unwrap();
        let rotated = TotpKey::new([2; 32]).with_previous([1; 32]);
        assert_eq!(rotated.open(1001, &sealed).unwrap(), b"totp-secret");
        let fresh = rotated
            .reseal(1001, &sealed)
            .expect("an old secret is resealed");
        assert_eq!(rotated.reseal(1001, &fresh), None);
        assert_eq!(
            TotpKey::new([2; 32]).open(1001, &fresh).unwrap(),
            b"totp-secret"
        );
        assert_eq!(TotpKey::new([2; 32]).open(1001, &sealed), None);
        assert_eq!(rotated.reseal(1002, &sealed), None);
    }

    #[test]
    fn keys_must_be_64_hex_characters() {
        assert!(TotpKey::from_hex(&KEY[..62]).is_err());
        assert!(TotpKey::from_hex(&KEY.replace('0', "g")).is_err());
        assert!(TotpKey::from_hex(KEY).is_ok());
    }
}
