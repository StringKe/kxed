//! TOTP 密钥的落库加密。数据库文件泄露时第二因素不随之泄露；AAD 绑定用户 id，
//! 密文被挪到另一个账户的行里也解不开。

use aes_gcm::aead::{Aead, KeyInit, Nonce, Payload};
use aes_gcm::Aes256Gcm;

pub const TOTP_KEY_ENV: &str = "FLY_TENANT_TOTP_KEY";

const NONCE_BYTES: usize = 12;

pub struct SecretBox(Aes256Gcm);

impl SecretBox {
    /// `key` 是 64 个十六进制字符（32 字节）。
    pub fn from_hex(key: &str) -> Result<Self, String> {
        let invalid = || format!("{TOTP_KEY_ENV} must be 64 hexadecimal characters");
        if key.len() != 64 {
            return Err(invalid());
        }
        let bytes = const_hex::decode(key).map_err(|_| invalid())?;
        Aes256Gcm::new_from_slice(&bytes)
            .map(Self)
            .map_err(|_| invalid())
    }

    /// 输出 hex(nonce || ciphertext)，nonce 每次随机生成；取不到系统随机数时返回 `None`。
    pub fn seal(&self, user: i64, plaintext: &[u8]) -> Option<String> {
        let nonce_bytes = crate::db::random_bytes::<NONCE_BYTES>()?;
        let nonce = Nonce::<Aes256Gcm>::from(nonce_bytes);
        let aad = associated_data(user);
        let ciphertext = self
            .0
            .encrypt(
                &nonce,
                Payload {
                    msg: plaintext,
                    aad: aad.as_bytes(),
                },
            )
            .ok()?;
        let mut sealed = nonce_bytes.to_vec();
        sealed.extend(ciphertext);
        Some(const_hex::encode(sealed))
    }

    /// 格式不对、密钥不对或 AAD 不符时返回 `None`。
    pub fn open(&self, user: i64, sealed: &str) -> Option<Vec<u8>> {
        let bytes = const_hex::decode(sealed).ok()?;
        if bytes.len() <= NONCE_BYTES {
            return None;
        }
        let (nonce, ciphertext) = bytes.split_at(NONCE_BYTES);
        let nonce = Nonce::<Aes256Gcm>::try_from(nonce).ok()?;
        let aad = associated_data(user);
        self.0
            .decrypt(
                &nonce,
                Payload {
                    msg: ciphertext,
                    aad: aad.as_bytes(),
                },
            )
            .ok()
    }
}

fn associated_data(user: i64) -> String {
    format!("kxed-fly-tenant:totp:{user}")
}

#[cfg(test)]
mod tests {
    use super::*;

    const KEY: &str = "000102030405060708090a0b0c0d0e0f101112131415161718191a1b1c1d1e1f";

    #[test]
    fn sealed_secrets_open_only_for_the_same_user_and_bytes() {
        let secrets = SecretBox::from_hex(KEY).unwrap();
        let sealed = secrets.seal(1001, b"totp-secret").unwrap();
        assert_eq!(secrets.open(1001, &sealed).unwrap(), b"totp-secret");
        assert_ne!(sealed, secrets.seal(1001, b"totp-secret").unwrap());
        assert_eq!(secrets.open(1002, &sealed), None);
        let mut tampered = const_hex::decode(&sealed).unwrap();
        let last = tampered.len() - 1;
        tampered[last] ^= 1;
        assert_eq!(secrets.open(1001, &const_hex::encode(tampered)), None);
        assert_eq!(secrets.open(1001, "zz"), None);
    }

    #[test]
    fn keys_must_be_64_hex_characters() {
        assert!(SecretBox::from_hex(&KEY[..62]).is_err());
        assert!(SecretBox::from_hex(&KEY.replace('0', "g")).is_err());
        assert!(SecretBox::from_hex(KEY).is_ok());
    }
}
