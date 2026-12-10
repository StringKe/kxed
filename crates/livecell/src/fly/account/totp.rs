use super::names::decode_totp_secret;
use super::primitives::random_bytes;
use super::AccountError;
use hmac::{Hmac, KeyInit, Mac};
use sha1::Sha1;
use sha2::Sha256;
use std::fmt;
use subtle::ConstantTimeEq;

/// RFC 6238 时间步长（秒）。
pub const STEP_SECONDS: i64 = 30;
/// 每次绑定生成的默认恢复码数量。
pub const RECOVERY_CODES: usize = 8;
/// 每条恢复码的随机熵字节数（80 bit）。
pub const RECOVERY_CODE_BYTES: usize = 10;
/// 每条恢复码的独立盐值字节数（128 bit）。
pub const RECOVERY_SALT_BYTES: usize = 16;
/// TOTP 原始密钥字节数（160 bit）。
pub const TOTP_SECRET_BYTES: usize = 20;

/// 生成的单条恢复码：明文只向用户展示一次，数据库仅保存 `salt_hex` 与 `digest_hex`。
#[derive(Clone, PartialEq, Eq)]
pub struct RecoveryCodeEntry {
    pub plaintext: String,
    pub salt_hex: String,
    pub digest_hex: String,
}

impl fmt::Debug for RecoveryCodeEntry {
    fn fmt(&self, formatter: &mut fmt::Formatter<'_>) -> fmt::Result {
        formatter
            .debug_struct("RecoveryCodeEntry")
            .field("plaintext", &"[REDACTED]")
            .field("salt_hex", &"[REDACTED]")
            .field("digest_hex", &"[REDACTED]")
            .finish()
    }
}

/// RFC 6238 TOTP（HMAC-SHA1、30 秒步长、6 位数字）与加盐 HMAC-SHA256 恢复码引擎，零表耦合。
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct TotpEngine {
    issuer: String,
}

impl TotpEngine {
    pub fn new(issuer: impl Into<String>) -> Self {
        Self {
            issuer: issuer.into(),
        }
    }

    pub fn issuer(&self) -> &str {
        &self.issuer
    }

    /// 生成 160-bit 随机 TOTP 原始密钥。
    pub fn generate_secret() -> Result<Vec<u8>, AccountError> {
        random_bytes::<TOTP_SECRET_BYTES>()
            .map(|bytes| bytes.to_vec())
            .ok_or(AccountError::Unavailable)
    }

    /// 将原始密钥编码为无填充 Base32（用于展示或二维码 URI）。
    pub fn encode_secret(secret: &[u8]) -> String {
        data_encoding::BASE32_NOPAD.encode(secret)
    }

    /// 解码 Base32 密钥（容忍大小写、空格与短横线）。
    pub fn decode_secret(encoded: &str) -> Option<Vec<u8>> {
        decode_totp_secret(encoded)
    }

    /// 构造标准 `otpauth://totp/...` 绑定 URI。
    pub fn provisioning_uri(&self, account_label: &str, secret: &[u8]) -> String {
        provisioning_uri(&self.issuer, account_label, secret)
    }

    /// 计算第 `step` 个 30 秒窗口的 6 位 TOTP 验证码。
    pub fn code_at(secret: &[u8], step: i64) -> String {
        totp_code(secret, step)
    }

    /// 判断输入是否为 6 位 ASCII 数字格式的 TOTP 验证码。
    pub fn is_totp_code(code: &str) -> bool {
        is_totp_code(code)
    }

    /// 常量时间校验 TOTP 验证码（前后各容忍 1 步时钟漂移）；命中时返回对应的 step，调用方应保证 step 单调递增防止重放。
    pub fn verify_code(secret: &[u8], code: &str, now_unix_secs: i64) -> Option<i64> {
        matching_step(secret, code.trim(), now_unix_secs)
    }

    /// 生成指定数量的随机恢复码及其加盐 HMAC-SHA256 摘要。
    pub fn generate_recovery_codes(count: usize) -> Result<Vec<RecoveryCodeEntry>, AccountError> {
        (0..count)
            .map(|_| {
                let plaintext = recovery_code(random_bytes::<RECOVERY_CODE_BYTES>()?);
                let salt = random_bytes::<RECOVERY_SALT_BYTES>()?;
                let digest_hex = recovery_digest(&salt, &plaintext)?;
                Some(RecoveryCodeEntry {
                    plaintext,
                    salt_hex: const_hex::encode(salt),
                    digest_hex,
                })
            })
            .collect::<Option<Vec<_>>>()
            .ok_or(AccountError::Unavailable)
    }

    /// 判断输入规整后是否符合恢复码格式（20 位十六进制字符）。
    pub fn is_recovery_code(code: &str) -> bool {
        is_recovery_code(code)
    }

    /// 计算恢复码的加盐 HMAC-SHA256 十六进制摘要（忽略大小写、空白与短横线）。
    pub fn recovery_digest(salt: &[u8], code: &str) -> Option<String> {
        recovery_digest(salt, code)
    }

    /// 常量时间校验恢复码与已存加盐摘要是否匹配。
    pub fn matches_recovery_code(salt: &[u8], expected_digest_hex: &str, code: &str) -> bool {
        let Some(actual) = recovery_digest(salt, code) else {
            return false;
        };
        bool::from(actual.as_bytes().ct_eq(expected_digest_hex.as_bytes()))
    }
}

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

pub(crate) fn matching_step(secret: &[u8], code: &str, now: i64) -> Option<i64> {
    if !is_totp_code(code) {
        return None;
    }
    let current = now.div_euclid(STEP_SECONDS);
    (current - 1..=current + 1)
        .find(|step| bool::from(totp_code(secret, *step).as_bytes().ct_eq(code.as_bytes())))
}

pub(crate) fn is_totp_code(code: &str) -> bool {
    code.len() == 6 && code.bytes().all(|byte| byte.is_ascii_digit())
}

pub(crate) fn provisioning_uri(issuer: &str, label: &str, secret: &[u8]) -> String {
    let issuer = kxed_utils::codec::encode_url_component(issuer);
    let label = kxed_utils::codec::encode_url_component(label);
    format!(
        "otpauth://totp/{issuer}:{label}?secret={}&issuer={issuer}&digits=6&period=30",
        TotpEngine::encode_secret(secret)
    )
}

pub(crate) fn recovery_code(bytes: [u8; RECOVERY_CODE_BYTES]) -> String {
    let hex = const_hex::encode(bytes);
    format!(
        "{}-{}-{}-{}",
        &hex[..5],
        &hex[5..10],
        &hex[10..15],
        &hex[15..]
    )
}

pub(crate) fn is_recovery_code(code: &str) -> bool {
    normalized_recovery_code(code).is_some()
}

pub(crate) fn recovery_digest(salt: &[u8], code: &str) -> Option<String> {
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
