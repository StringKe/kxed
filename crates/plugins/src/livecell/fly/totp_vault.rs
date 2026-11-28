//! Fly 账户 TOTP 密钥的落库加密。当前密文采用绑定账户 id 用途串的 `Crypto` base64url 编码，挪到其他账户行无法解开；
//! 同时支持只读解密 `hex(nonce || AES-256-GCM)` 32 字节密钥密文，通过两步验证或执行 `fly totp rekey` 时重加密为当前格式。

use aes_gcm::aead::{Aead, KeyInit, Payload};
use aes_gcm::Aes256Gcm;
use kxed_core::crypto::{AppKey, Crypto};
use kxed_livecell::fly::seaorm::account::TotpSealer;
use std::fmt;

const LEGACY_NONCE_BYTES: usize = 12;

/// 全部进程必须配置同一组密钥：`new` 的主密钥负责加密，`with_previous`（对应 `app.previous_keys`）与 `with_legacy_key` 仅用于解密。
#[derive(Clone)]
pub struct TotpVault {
    all: Crypto,
    current: Crypto,
    legacy: Vec<Aes256Gcm>,
}

impl fmt::Debug for TotpVault {
    fn fmt(&self, formatter: &mut fmt::Formatter<'_>) -> fmt::Result {
        formatter.write_str("TotpVault([redacted])")
    }
}

impl TotpVault {
    pub fn new(key: AppKey) -> Self {
        let current = Crypto::new(key);
        Self {
            all: current.clone(),
            current,
            legacy: Vec::new(),
        }
    }

    #[must_use]
    pub fn with_previous(mut self, key: AppKey) -> Self {
        self.all = self.all.with_previous(key);
        self
    }

    /// 登记解密 `hex(nonce || AES-256-GCM)` 密文所需的 32 字节密钥（显式 `fly.accounts.totp_key`，或由 `app.key` 按用途 `fly totp` 派生）。
    #[must_use]
    pub fn with_legacy_key(mut self, key: [u8; 32]) -> Self {
        self.legacy.push(Aes256Gcm::new(&key.into()));
        self
    }

    fn open_legacy(&self, user: i64, sealed: &str) -> Option<Vec<u8>> {
        let bytes = const_hex::decode(sealed).ok()?;
        if bytes.len() <= LEGACY_NONCE_BYTES {
            return None;
        }
        let (nonce, ciphertext) = bytes.split_at(LEGACY_NONCE_BYTES);
        let nonce = <[u8; LEGACY_NONCE_BYTES]>::try_from(nonce).ok()?;
        let aad = format!("kxed-fly:totp:{user}");
        self.legacy.iter().find_map(|key| {
            let payload = Payload {
                msg: ciphertext,
                aad: aad.as_bytes(),
            };
            key.decrypt(&nonce.into(), payload).ok()
        })
    }
}

fn purpose(user: i64) -> String {
    format!("fly totp:{user}")
}

impl TotpSealer for TotpVault {
    fn seal(&self, user: i64, plaintext: &[u8]) -> Option<String> {
        self.all.encrypt(&purpose(user), plaintext).ok()
    }

    fn open(&self, user: i64, sealed: &str) -> Option<Vec<u8>> {
        self.all
            .decrypt(&purpose(user), sealed)
            .ok()
            .or_else(|| self.open_legacy(user, sealed))
    }

    fn reseal(&self, user: i64, sealed: &str) -> Option<String> {
        if self.current.decrypt(&purpose(user), sealed).is_ok() {
            return None;
        }
        self.seal(user, &self.open(user, sealed)?)
    }
}
