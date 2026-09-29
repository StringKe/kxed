//! RFC 6238 TOTP：HMAC-SHA1、30 秒一步、6 位数字。恢复码只保存 SHA-256 摘要，明文只在启用时显示一次。

use hmac::{Hmac, Mac};
use sha1::Sha1;
use sha2::{Digest, Sha256};
use subtle::ConstantTimeEq;

pub const STEP_SECONDS: i64 = 30;
pub const RECOVERY_CODES: usize = 8;

pub fn code_at(secret: &[u8], step: i64) -> String {
    let mut mac = Hmac::<Sha1>::new_from_slice(secret).expect("HMAC accepts keys of any length");
    mac.update(&(step as u64).to_be_bytes());
    let digest = mac.finalize().into_bytes();
    let offset = usize::from(digest[digest.len() - 1] & 0x0f);
    let value = u32::from_be_bytes([
        digest[offset] & 0x7f,
        digest[offset + 1],
        digest[offset + 2],
        digest[offset + 3],
    ]);
    format!("{:06}", value % 1_000_000)
}

/// 前后各容忍一步时钟漂移；返回命中的 step，调用方据此拒绝不晚于上次成功的 step，同一个码因此只能用一次。
pub fn matching_step(secret: &[u8], code: &str, now: i64) -> Option<i64> {
    if code.len() != 6 || !code.bytes().all(|byte| byte.is_ascii_digit()) {
        return None;
    }
    let current = now.div_euclid(STEP_SECONDS);
    (current - 1..=current + 1)
        .find(|step| bool::from(code_at(secret, *step).as_bytes().ct_eq(code.as_bytes())))
}

pub fn is_totp_code(code: &str) -> bool {
    code.len() == 6 && code.bytes().all(|byte| byte.is_ascii_digit())
}

pub fn encoded_secret(secret: &[u8]) -> String {
    data_encoding::BASE32_NOPAD.encode(secret)
}

pub fn provisioning_uri(username: &str, secret: &[u8]) -> String {
    let label: String = username
        .chars()
        .filter(char::is_ascii_alphanumeric)
        .collect();
    format!("otpauth://totp/kxed-fly-tenant:{label}?secret={}&issuer=kxed-fly-tenant&digits=6&period=30", encoded_secret(secret))
}

pub fn recovery_code(bytes: [u8; 5]) -> String {
    let hex = const_hex::encode(bytes);
    format!("{}-{}", &hex[..5], &hex[5..])
}

pub fn recovery_digest(code: &str) -> String {
    let normalized: String = code
        .trim()
        .chars()
        .filter(|character| *character != '-')
        .flat_map(char::to_lowercase)
        .collect();
    const_hex::encode(Sha256::digest(normalized.as_bytes()))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn matches_the_rfc_6238_sha1_vector() {
        let secret = b"12345678901234567890";
        assert_eq!(code_at(secret, 59 / STEP_SECONDS), "287082");
        assert_eq!(code_at(secret, 1_111_111_109 / STEP_SECONDS), "081804");
    }

    #[test]
    fn accepts_one_step_of_drift_and_rejects_malformed_codes() {
        let secret = b"kxed-fly-tenant-test";
        let now = 1_700_000_000;
        let step = now / STEP_SECONDS;
        assert_eq!(
            matching_step(secret, &code_at(secret, step - 1), now),
            Some(step - 1)
        );
        assert_eq!(matching_step(secret, &code_at(secret, step + 2), now), None);
        assert_eq!(matching_step(secret, "12345", now), None);
        assert_eq!(matching_step(secret, "abcdef", now), None);
    }

    #[test]
    fn recovery_digest_ignores_case_and_separator() {
        let code = recovery_code([0xab, 0xcd, 0xef, 0x01, 0x23]);
        assert_eq!(code, "abcde-f0123");
        assert_eq!(recovery_digest(&code), recovery_digest(" ABCDEF0123 "));
    }
}
