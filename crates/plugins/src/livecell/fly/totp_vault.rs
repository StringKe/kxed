//! Fly 账户 TOTP 密钥的落库加密。密文采用绑定账户 id 用途串的 `Crypto` base64url 编码，挪到其他账户行无法解开。

use kxed_core::crypto::{AppKey, Crypto};
use kxed_livecell::fly::seaorm::account::TotpSealer;
use std::fmt;

/// 全部进程必须配置同一组密钥：`new` 的主密钥负责加密，`with_previous`（对应 `app.previous_keys`）仅用于密钥轮换解密。
#[derive(Clone)]
pub struct TotpVault {
    all: Crypto,
    current: Crypto,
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
        }
    }

    #[must_use]
    pub fn with_previous(mut self, key: AppKey) -> Self {
        self.all = self.all.with_previous(key);
        self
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
        self.all.decrypt(&purpose(user), sealed).ok()
    }

    fn reseal(&self, user: i64, sealed: &str) -> Option<String> {
        if self.current.decrypt(&purpose(user), sealed).is_ok() {
            return None;
        }
        self.seal(user, &self.open(user, sealed)?)
    }
}
