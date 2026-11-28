//! 账户 service 用例的 `TotpSealer`：与宿主的 `TotpVault` 一样用 `Crypto`，按账户 id 取用途，旧 key 只用于解开。

use crate::fly::seaorm::account::TotpSealer;
use kxed_core::crypto::{AppKey, Crypto};

pub(super) struct TestSealer {
    all: Crypto,
    current: Crypto,
}

fn app_key(key: [u8; 32]) -> AppKey {
    AppKey::from_bytes(&[key, key].concat()).unwrap()
}

fn purpose(user: i64) -> String {
    format!("fly totp:{user}")
}

impl TestSealer {
    pub(super) fn new(key: [u8; 32]) -> Self {
        let current = Crypto::new(app_key(key));
        Self {
            all: current.clone(),
            current,
        }
    }

    pub(super) fn from_hex(key: &str) -> Self {
        let mut bytes = [0; 32];
        const_hex::decode_to_slice(key, &mut bytes).unwrap();
        Self::new(bytes)
    }

    pub(super) fn with_previous(self, key: [u8; 32]) -> Self {
        Self {
            all: self.all.with_previous(app_key(key)),
            current: self.current,
        }
    }
}

impl TotpSealer for TestSealer {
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
