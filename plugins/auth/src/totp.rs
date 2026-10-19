//! RFC 6238 TOTP（HMAC-SHA1、30 秒一步、6 位）与恢复码，给不用 Fly 的应用做两步验证。
//! 密钥落库前由应用加密（`ctx.crypto()`）；命中的 step 要持久化，拒绝不晚于上次成功的 step，同一个码只能用一次。

use percent_encoding::{utf8_percent_encode, AsciiSet, NON_ALPHANUMERIC};
use ring::hmac;
use std::fmt;
use subtle::ConstantTimeEq;
use zeroize::Zeroizing;

pub const TOTP_STEP_SECONDS: i64 = 30;
const SECRET_BYTES: usize = 20;
const RECOVERY_CODE_BYTES: usize = 10;
const RECOVERY_SALT_BYTES: usize = 16;
const MAX_RECOVERY_CODES: usize = 64;

#[non_exhaustive]
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum TotpError {
    /// 密钥不是合法的 base32，或解码后不是 20 字节。
    InvalidSecret,
    /// 取不到系统随机数。
    Unavailable,
}

impl fmt::Display for TotpError {
    fn fmt(&self, formatter: &mut fmt::Formatter<'_>) -> fmt::Result {
        formatter.write_str(match self {
            Self::InvalidSecret => "TOTP secret must be base32 of 20 bytes",
            Self::Unavailable => "system randomness is unavailable",
        })
    }
}

impl std::error::Error for TotpError {}

/// 取不到随机数时原样重发可能成功；密钥不合法是存储或配置里的数据问题，响应不回显它。
impl kxed_core::CallFailure for TotpError {
    fn code(&self) -> &'static str {
        match self {
            Self::InvalidSecret => "totp_invalid_secret",
            Self::Unavailable => "random_unavailable",
        }
    }

    fn class(&self) -> kxed_core::FailureClass {
        match self {
            Self::InvalidSecret => kxed_core::FailureClass::Settled,
            Self::Unavailable => kxed_core::FailureClass::NotExecuted,
        }
    }
}

impl From<TotpError> for kxed_core::AppErr {
    #[track_caller]
    fn from(error: TotpError) -> Self {
        use kxed_core::CallFailure;
        match error {
            TotpError::InvalidSecret => kxed_core::AppErr::internal(error)
                .with_code(error.code())
                .with_failure(&error),
            TotpError::Unavailable => {
                kxed_core::call_failure_error_of(&error, kxed_core::StatusCode::SERVICE_UNAVAILABLE)
            }
        }
    }
}

/// 一个账户的 TOTP 共享密钥；`Debug` 不输出内容，内存在 drop 时清零。
#[derive(Clone)]
pub struct TotpSecret(Zeroizing<[u8; SECRET_BYTES]>);

impl fmt::Debug for TotpSecret {
    fn fmt(&self, formatter: &mut fmt::Formatter<'_>) -> fmt::Result {
        formatter.write_str("TotpSecret([redacted])")
    }
}

const URI_COMPONENT: &AsciiSet = &NON_ALPHANUMERIC
    .remove(b'-')
    .remove(b'.')
    .remove(b'_')
    .remove(b'~');

impl TotpSecret {
    pub fn generate() -> Result<Self, TotpError> {
        let mut bytes = Zeroizing::new([0u8; SECRET_BYTES]);
        getrandom::fill(bytes.as_mut_slice()).map_err(|_| TotpError::Unavailable)?;
        Ok(Self(bytes))
    }

    pub fn from_bytes(bytes: &[u8]) -> Result<Self, TotpError> {
        let bytes: [u8; SECRET_BYTES] = bytes.try_into().map_err(|_| TotpError::InvalidSecret)?;
        Ok(Self(Zeroizing::new(bytes)))
    }

    /// 验证器 App 手动输入的写法：大写 base32、无填充；空格与小写也接受。
    pub fn from_base32(text: &str) -> Result<Self, TotpError> {
        let compact: String = text
            .chars()
            .filter(|character| !character.is_whitespace())
            .flat_map(char::to_uppercase)
            .collect();
        let bytes = Zeroizing::new(
            data_encoding::BASE32_NOPAD
                .decode(compact.as_bytes())
                .map_err(|_| TotpError::InvalidSecret)?,
        );
        Self::from_bytes(&bytes)
    }

    pub fn as_bytes(&self) -> &[u8] {
        self.0.as_slice()
    }

    pub fn base32(&self) -> String {
        data_encoding::BASE32_NOPAD.encode(self.as_bytes())
    }

    /// 二维码内容 `otpauth://totp/<issuer>:<account>?...`，issuer 与 account 按 RFC 3986 百分号编码。
    pub fn provisioning_uri(&self, issuer: &str, account: &str) -> String {
        let issuer = utf8_percent_encode(issuer, URI_COMPONENT);
        let label = utf8_percent_encode(account, URI_COMPONENT);
        format!(
            "otpauth://totp/{issuer}:{label}?secret={}&issuer={issuer}&digits=6&period=30",
            self.base32()
        )
    }

    /// 第 `step` 个 30 秒窗口的 6 位码。
    pub fn code(&self, step: i64) -> String {
        let key = hmac::Key::new(hmac::HMAC_SHA1_FOR_LEGACY_USE_ONLY, self.as_bytes());
        let digest = hmac::sign(&key, &(step as u64).to_be_bytes());
        let digest = digest.as_ref();
        let offset = usize::from(digest[digest.len() - 1] & 0x0f);
        let value = u32::from_be_bytes([
            digest[offset] & 0x7f,
            digest[offset + 1],
            digest[offset + 2],
            digest[offset + 3],
        ]);
        format!("{:06}", value % 1_000_000)
    }

    /// 前后各容忍一步时钟漂移，只接受晚于 `last_step`（上次成功的 step）的码，返回命中的 step；
    /// 调用方按「已存 step 早于它」条件写回，同一个码在窗口内不能用第二次。
    pub fn verify(&self, code: &str, unix_seconds: i64, last_step: Option<i64>) -> Option<i64> {
        let code = code.trim();
        if !is_totp_code(code) {
            return None;
        }
        let current = unix_seconds.div_euclid(TOTP_STEP_SECONDS);
        (current - 1..=current + 1)
            .filter(|step| last_step.is_none_or(|last| *step > last))
            .find(|step| bool::from(self.code(*step).as_bytes().ct_eq(code.as_bytes())))
    }
}

pub(crate) fn is_totp_code(code: &str) -> bool {
    code.len() == 6 && code.bytes().all(|byte| byte.is_ascii_digit())
}

/// 生成 `count` 个 80 bit 恢复码，写成 `xxxxx-xxxxx-xxxxx-xxxxx`；明文只在启用时给用户看一次，落库只存 [`hash_recovery_code`] 的结果。
pub fn recovery_codes(count: usize) -> Result<Vec<String>, TotpError> {
    (0..count.min(MAX_RECOVERY_CODES))
        .map(|_| {
            let mut bytes = [0u8; RECOVERY_CODE_BYTES];
            getrandom::fill(&mut bytes).map_err(|_| TotpError::Unavailable)?;
            let hex = const_hex::encode(bytes);
            Ok(format!(
                "{}-{}-{}-{}",
                &hex[..5],
                &hex[5..10],
                &hex[10..15],
                &hex[15..]
            ))
        })
        .collect()
}

/// 逐条加盐的 HMAC-SHA256 摘要 `hex(salt):hex(mac)`；数据库泄露后无法用一张预算表批量反查。格式不对时返回 `None`。
pub fn hash_recovery_code(code: &str) -> Result<Option<String>, TotpError> {
    let Some(normalized) = normalized_recovery_code(code) else {
        return Ok(None);
    };
    let mut salt = [0u8; RECOVERY_SALT_BYTES];
    getrandom::fill(&mut salt).map_err(|_| TotpError::Unavailable)?;
    let mac = recovery_mac(&salt, &normalized);
    Ok(Some(format!(
        "{}:{}",
        const_hex::encode(salt),
        const_hex::encode(mac)
    )))
}

/// 常量时间比较；大小写、空白与分隔符不影响结果，存储值格式不对时返回 false。
pub fn matches_recovery_code(code: &str, stored: &str) -> bool {
    let (Some(normalized), Some((salt, mac))) =
        (normalized_recovery_code(code), stored.split_once(':'))
    else {
        return false;
    };
    let (Ok(salt), Ok(mac)) = (const_hex::decode(salt), const_hex::decode(mac)) else {
        return false;
    };
    bool::from(recovery_mac(&salt, &normalized).as_slice().ct_eq(&mac))
}

fn recovery_mac(salt: &[u8], normalized: &str) -> Vec<u8> {
    let key = hmac::Key::new(hmac::HMAC_SHA256, salt);
    hmac::sign(&key, normalized.as_bytes()).as_ref().to_vec()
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
    fn matches_the_rfc_6238_sha1_vectors() {
        let secret = TotpSecret::from_bytes(b"12345678901234567890").unwrap();
        assert_eq!(secret.code(59 / TOTP_STEP_SECONDS), "287082");
        assert_eq!(secret.code(1_111_111_109 / TOTP_STEP_SECONDS), "081804");
        assert_eq!(secret.code(1_234_567_890 / TOTP_STEP_SECONDS), "005924");
    }

    #[test]
    fn accepts_one_step_of_drift_and_rejects_malformed_codes() {
        let secret = TotpSecret::generate().unwrap();
        let now = 1_700_000_000;
        let step = now / TOTP_STEP_SECONDS;
        assert_eq!(
            secret.verify(&secret.code(step - 1), now, None),
            Some(step - 1)
        );
        assert_eq!(secret.verify(&secret.code(step), now, None), Some(step));
        assert_eq!(secret.verify(&secret.code(step + 2), now, None), None);
        assert_eq!(secret.verify("12345", now, None), None);
        assert_eq!(secret.verify("abcdef", now, None), None);
    }

    #[test]
    fn a_code_at_or_before_the_last_used_step_is_rejected() {
        let secret = TotpSecret::generate().unwrap();
        let now = 1_700_000_000;
        let step = now / TOTP_STEP_SECONDS;
        let code = secret.code(step);
        assert_eq!(secret.verify(&code, now, Some(step - 1)), Some(step));
        assert_eq!(secret.verify(&code, now, Some(step)), None);
        assert_eq!(secret.verify(&secret.code(step - 1), now, Some(step)), None);
        assert_eq!(
            secret.verify(&secret.code(step + 1), now, Some(step)),
            Some(step + 1)
        );
    }

    #[test]
    fn totp_errors_convert_to_app_errors() {
        let random = || -> Result<(), kxed_core::AppErr> { Err(TotpError::Unavailable)? };
        let random = random().unwrap_err();
        assert_eq!(random.status(), kxed_core::StatusCode::SERVICE_UNAVAILABLE);
        assert_eq!(random.code(), Some("random_unavailable"));
        let invalid = || -> Result<TotpSecret, kxed_core::AppErr> {
            Ok(TotpSecret::from_base32("not base32")?)
        };
        let invalid = invalid().unwrap_err();
        assert_eq!(
            invalid.status(),
            kxed_core::StatusCode::INTERNAL_SERVER_ERROR
        );
        assert_eq!(invalid.code(), Some("totp_invalid_secret"));
    }

    #[test]
    fn secrets_round_trip_through_base32_and_never_print() {
        let secret = TotpSecret::from_bytes(b"12345678901234567890").unwrap();
        assert_eq!(secret.base32(), "GEZDGNBVGY3TQOJQGEZDGNBVGY3TQOJQ");
        let parsed = TotpSecret::from_base32("gezd gnbv gy3t qojq gezd gnbv gy3t qojq").unwrap();
        assert_eq!(parsed.as_bytes(), secret.as_bytes());
        assert_eq!(
            TotpSecret::from_base32("GEZDGNBV").unwrap_err(),
            TotpError::InvalidSecret
        );
        assert_eq!(format!("{secret:?}"), "TotpSecret([redacted])");
        assert_eq!(secret.provisioning_uri("Acme App", "dave@acme"), "otpauth://totp/Acme%20App:dave%40acme?secret=GEZDGNBVGY3TQOJQGEZDGNBVGY3TQOJQ&issuer=Acme%20App&digits=6&period=30");
    }

    #[test]
    fn recovery_codes_verify_only_against_their_own_salted_digest() {
        let codes = recovery_codes(8).unwrap();
        assert_eq!(codes.len(), 8);
        assert_eq!(codes[0].len(), 23);
        let stored = hash_recovery_code(&codes[0]).unwrap().unwrap();
        assert_ne!(stored, hash_recovery_code(&codes[0]).unwrap().unwrap());
        assert!(matches_recovery_code(&codes[0], &stored));
        assert!(matches_recovery_code(
            &format!(" {} ", codes[0].to_uppercase().replace('-', "")),
            &stored
        ));
        assert!(!matches_recovery_code(&codes[1], &stored));
        assert!(!matches_recovery_code(&codes[0], "not-a-digest"));
        assert_eq!(hash_recovery_code("abcde-f0123").unwrap(), None);
    }
}
