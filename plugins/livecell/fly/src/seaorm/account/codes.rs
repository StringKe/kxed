//! RFC 6238 TOTP：HMAC-SHA1、30 秒一步、6 位数字。恢复码 80 bit，只保存逐条加盐的 HMAC-SHA256 摘要，
//! 明文只在启用时显示一次；数据库泄露后也无法用一张预算表批量反查。

use hmac::{Hmac, KeyInit, Mac};
use percent_encoding::{utf8_percent_encode, AsciiSet, NON_ALPHANUMERIC};
use sha1::Sha1;
use sha2::Sha256;
use subtle::ConstantTimeEq;

pub const STEP_SECONDS: i64 = 30;
pub const RECOVERY_CODES: usize = 8;
pub const RECOVERY_CODE_BYTES: usize = 10;
pub const RECOVERY_SALT_BYTES: usize = 16;
pub const TOTP_SECRET_BYTES: usize = 20;

/// 第 `step` 个 30 秒窗口的 6 位码。验证器 App 与测试用它算出当前码。
pub fn totp_code(secret: &[u8], step: i64) -> String {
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
pub(super) fn matching_step(secret: &[u8], code: &str, now: i64) -> Option<i64> {
    if !is_totp_code(code) {
        return None;
    }
    let current = now.div_euclid(STEP_SECONDS);
    (current - 1..=current + 1)
        .find(|step| bool::from(totp_code(secret, *step).as_bytes().ct_eq(code.as_bytes())))
}

pub(super) fn is_totp_code(code: &str) -> bool {
    code.len() == 6 && code.bytes().all(|byte| byte.is_ascii_digit())
}

pub(super) fn encoded_secret(secret: &[u8]) -> String {
    data_encoding::BASE32_NOPAD.encode(secret)
}

/// RFC 3986 的 unreserved 字符原样保留，其余按 UTF-8 百分号编码。
const URI_COMPONENT: &AsciiSet = &NON_ALPHANUMERIC
    .remove(b'-')
    .remove(b'.')
    .remove(b'_')
    .remove(b'~');

pub(super) fn provisioning_uri(issuer: &str, username: &str, secret: &[u8]) -> String {
    let issuer = utf8_percent_encode(issuer, URI_COMPONENT);
    let label = utf8_percent_encode(username, URI_COMPONENT);
    format!(
        "otpauth://totp/{issuer}:{label}?secret={}&issuer={issuer}&digits=6&period=30",
        encoded_secret(secret)
    )
}

/// 80 bit 随机数写成四组 `xxxxx-xxxxx-xxxxx-xxxxx`。
pub(super) fn recovery_code(bytes: [u8; RECOVERY_CODE_BYTES]) -> String {
    let hex = const_hex::encode(bytes);
    format!(
        "{}-{}-{}-{}",
        &hex[..5],
        &hex[5..10],
        &hex[10..15],
        &hex[15..]
    )
}

/// 规整后不是 20 个十六进制字符就不可能是恢复码，不必再查库。
pub(super) fn is_recovery_code(code: &str) -> bool {
    normalized_recovery_code(code).is_some()
}

/// 大小写、空白与分隔符不影响结果；格式不对时返回 `None`。
pub(super) fn recovery_digest(salt: &[u8], code: &str) -> Option<String> {
    let normalized = normalized_recovery_code(code)?;
    let mut mac = Hmac::<Sha256>::new_from_slice(salt).expect("HMAC accepts keys of any length");
    mac.update(normalized.as_bytes());
    Some(const_hex::encode(mac.finalize().into_bytes()))
}

fn normalized_recovery_code(code: &str) -> Option<String> {
    let normalized: String = code
        .chars()
        .filter(|character| *character != '-' && !character.is_whitespace())
        .flat_map(char::to_lowercase)
        .collect();
    (normalized.len() == RECOVERY_CODE_BYTES * 2
        && normalized.bytes().all(|byte| byte.is_ascii_hexdigit()))
    .then_some(normalized)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn matches_the_rfc_6238_sha1_vector() {
        let secret = b"12345678901234567890";
        assert_eq!(totp_code(secret, 59 / STEP_SECONDS), "287082");
        assert_eq!(totp_code(secret, 1_111_111_109 / STEP_SECONDS), "081804");
    }

    #[test]
    fn accepts_one_step_of_drift_and_rejects_malformed_codes() {
        let secret = b"kxed-fly-tenant-test";
        let now = 1_700_000_000;
        let step = now / STEP_SECONDS;
        assert_eq!(
            matching_step(secret, &totp_code(secret, step - 1), now),
            Some(step - 1)
        );
        assert_eq!(
            matching_step(secret, &totp_code(secret, step + 2), now),
            None
        );
        assert_eq!(matching_step(secret, "12345", now), None);
        assert_eq!(matching_step(secret, "abcdef", now), None);
    }

    #[test]
    fn recovery_codes_have_four_groups_and_salted_digests() {
        let bytes = [0xab, 0xcd, 0xef, 0x01, 0x23, 0x45, 0x67, 0x89, 0x0a, 0xbc];
        let code = recovery_code(bytes);
        assert_eq!(code, "abcde-f0123-45678-90abc");
        let salt = [7u8; RECOVERY_SALT_BYTES];
        let digest = recovery_digest(&salt, &code).unwrap();
        assert_eq!(
            Some(digest.clone()),
            recovery_digest(&salt, " ABCDEF012345678 90ABC ")
        );
        assert_ne!(
            Some(digest),
            recovery_digest(&[8u8; RECOVERY_SALT_BYTES], &code)
        );
        assert_eq!(recovery_digest(&salt, "abcde-f0123"), None);
        assert_eq!(recovery_digest(&salt, "abcde-f0123-45678-90abz"), None);
    }

    #[test]
    fn provisioning_uris_carry_issuer_and_label() {
        let uri = provisioning_uri("Acme Fly", "dave@acme", b"12345678901234567890");
        assert_eq!(uri, "otpauth://totp/Acme%20Fly:dave%40acme?secret=GEZDGNBVGY3TQOJQGEZDGNBVGY3TQOJQ&issuer=Acme%20Fly&digits=6&period=30");
    }
}
