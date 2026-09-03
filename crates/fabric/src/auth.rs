use kxed_core::ExposeSecret;
use kxed_core::SecretString;

const AUTH_CONTEXT: &str = "kxed-fabric-psk-v1";
pub const MAC_LEN: usize = 16;
pub const NONCE_LEN: usize = 16;

#[derive(Clone)]
pub struct AuthKey {
    key: [u8; 32],
}

impl AuthKey {
    pub fn from_secret(secret: &SecretString) -> Self {
        let key = blake3::derive_key(AUTH_CONTEXT, secret.expose_secret().as_bytes());
        Self { key }
    }

    pub fn compute_mac(&self, data: &[u8]) -> [u8; MAC_LEN] {
        let hash = blake3::keyed_hash(&self.key, data);
        let mut mac = [0u8; MAC_LEN];
        mac.copy_from_slice(&hash.as_bytes()[..MAC_LEN]);
        mac
    }

    pub fn verify_mac(&self, data: &[u8], expected: &[u8; MAC_LEN]) -> bool {
        let actual = self.compute_mac(data);
        constant_time_eq(&actual, expected)
    }
}

fn constant_time_eq(a: &[u8; MAC_LEN], b: &[u8; MAC_LEN]) -> bool {
    let mut diff = 0u8;
    for i in 0..MAC_LEN {
        diff |= a[i] ^ b[i];
    }
    diff == 0
}

pub fn generate_nonce() -> [u8; NONCE_LEN] {
    use std::sync::atomic::{AtomicU64, Ordering};
    static SEQ: AtomicU64 = AtomicU64::new(1);
    let t = std::time::SystemTime::now()
        .duration_since(std::time::UNIX_EPOCH)
        .unwrap_or_default()
        .as_nanos();
    let s = SEQ.fetch_add(1, Ordering::Relaxed);
    let p = std::process::id();
    let mut input = [0u8; 32];
    input[..16].copy_from_slice(&t.to_le_bytes());
    input[16..24].copy_from_slice(&s.to_le_bytes());
    input[24..28].copy_from_slice(&p.to_le_bytes());
    let hash = blake3::hash(&input);
    let mut nonce = [0u8; NONCE_LEN];
    nonce.copy_from_slice(&hash.as_bytes()[..NONCE_LEN]);
    nonce
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn derives_deterministic_keys() {
        let secret = SecretString::from("test-password-1234");
        let key1 = AuthKey::from_secret(&secret);
        let key2 = AuthKey::from_secret(&secret);
        assert_eq!(key1.key, key2.key);
    }

    #[test]
    fn verifies_matching_mac() {
        let secret = SecretString::from("secret-key");
        let auth = AuthKey::from_secret(&secret);
        let data = b"fabric-handshake-payload";
        let mac = auth.compute_mac(data);
        assert!(auth.verify_mac(data, &mac));
    }

    #[test]
    fn rejects_mismatched_mac_or_data() {
        let secret = SecretString::from("secret-key");
        let auth = AuthKey::from_secret(&secret);
        let data = b"fabric-handshake-payload";
        let mac = auth.compute_mac(data);
        assert!(!auth.verify_mac(b"other-payload", &mac));

        let other_auth = AuthKey::from_secret(&SecretString::from("other-secret"));
        assert!(!other_auth.verify_mac(data, &mac));
    }
}
