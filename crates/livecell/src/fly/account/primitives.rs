//! 零表耦合、零 SQL 依赖的账户安全原语，供自建业务用户表（如 `hub_employees`）直接复用：
//! - [`PasswordHasher`]：Argon2id 密码哈希、并发信号量限流、常量时间校验、参数升级与可配最短字符数；
//! - [`TotpEngine`]：RFC 6238 TOTP 生成/校验、密钥生成、otpauth URI、恢复码生成与加盐 HMAC-SHA256 摘要校验；
//! - [`SecurityStamp`]：随机安全戳生成与常量时间比对；
//! - [`TotpSealer`]：TOTP 密钥落库加密抽象接口（宿主实现见 `kxed_plugins::livecell::TotpVault`）。

use super::names::decode_totp_secret;
use super::AccountError;
use argon2::{Argon2, PasswordHash, PasswordHasher as _, PasswordVerifier as _};
use hmac::{Hmac, KeyInit, Mac};
use sha1::Sha1;
use sha2::Sha256;
use std::fmt;
use std::sync::Arc;
use subtle::ConstantTimeEq;
use tokio::sync::Semaphore;

pub use argon2::Params as PasswordParams;

/// 缺省密码最短字符数。
pub const MIN_PASSWORD_CHARS: usize = 12;
/// 密码最大字节数上限（避免超长输入拖慢哈希）。
pub const MAX_PASSWORD_BYTES: usize = 256;
/// 缺省密码运算并发上限：argon2 每次占 `m_cost`（缺省 19 MiB）内存与一个阻塞线程。
const MAX_DEFAULT_CONCURRENCY: usize = 8;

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
/// 随机安全戳字节数（128 bit）。
pub const SECURITY_STAMP_BYTES: usize = 16;

/// 缺省密码运算并发：可用核数，至少 1、至多 8。
pub fn default_password_concurrency() -> usize {
    std::thread::available_parallelism()
        .map_or(1, std::num::NonZeroUsize::get)
        .clamp(1, MAX_DEFAULT_CONCURRENCY)
}

/// 取系统加密安全随机字节；取不到系统随机数时返回 `None`，绝不回退弱随机。
pub(crate) fn random_bytes<const N: usize>() -> Option<[u8; N]> {
    let mut bytes = [0u8; N];
    getrandom::fill(&mut bytes).ok()?;
    Some(bytes)
}

/// 基于 Argon2id + 并发信号量 + 常量时间校验的密码哈希器，零表耦合。
#[derive(Clone)]
pub struct PasswordHasher {
    params: PasswordParams,
    min_chars: usize,
    permits: Arc<Semaphore>,
}

impl fmt::Debug for PasswordHasher {
    fn fmt(&self, formatter: &mut fmt::Formatter<'_>) -> fmt::Result {
        formatter
            .debug_struct("PasswordHasher")
            .field("min_chars", &self.min_chars)
            .field("available_permits", &self.permits.available_permits())
            .finish()
    }
}

impl Default for PasswordHasher {
    fn default() -> Self {
        Self::new()
    }
}

impl PasswordHasher {
    /// 使用默认 Argon2id 参数、默认并发度（1..=8）与默认最短长度（12 字符）构造。
    pub fn new() -> Self {
        Self::with_params_and_concurrency(PasswordParams::default(), default_password_concurrency())
    }

    /// 按指定 Argon2id 参数与并发度构造（0 按 1 计）；不做任何 argon2 运算，可在 async 上下文直接调用。
    pub fn with_params_and_concurrency(params: PasswordParams, concurrency: usize) -> Self {
        Self {
            params,
            min_chars: MIN_PASSWORD_CHARS,
            permits: Arc::new(Semaphore::new(concurrency.max(1))),
        }
    }

    pub fn with_params(mut self, params: PasswordParams) -> Self {
        self.params = params;
        self
    }

    pub fn with_concurrency(mut self, concurrency: usize) -> Self {
        self.permits = Arc::new(Semaphore::new(concurrency.max(1)));
        self
    }

    /// 设置新密码最短字符数（传入 0 按 1 计）。
    pub fn with_min_chars(mut self, min_chars: usize) -> Self {
        self.min_chars = min_chars.max(1);
        self
    }

    pub fn min_chars(&self) -> usize {
        self.min_chars
    }

    /// 对新密码进行 Argon2id 哈希；不满足最短字符数或超过最大字节数时返回 `PasswordRejected`。
    pub async fn hash(&self, password: &str) -> Result<String, AccountError> {
        if password.chars().count() < self.min_chars || password.len() > MAX_PASSWORD_BYTES {
            return Err(AccountError::PasswordRejected);
        }
        let (password, params) = (password.to_owned(), self.params.clone());
        self.blocking(move || hash_blocking(&params, &password))
            .await?
    }

    /// 常量时间校验密码。`hash` 为 `None` 时按当前参数执行一次等成本虚拟哈希并恒返回 `Ok(false)`，避免通过耗时泄露账户是否存在。
    pub async fn verify(
        &self,
        password: &str,
        hash: Option<&str>,
    ) -> Result<bool, AccountError> {
        if password.len() > MAX_PASSWORD_BYTES {
            return Ok(false);
        }
        let password = password.to_owned();
        let Some(hash) = hash.map(str::to_owned) else {
            let params = self.params.clone();
            self.blocking(move || hash_blocking(&params, &password))
                .await??;
            return Ok(false);
        };
        self.blocking(move || verify_blocking(&password, &hash))
            .await?
    }

    /// 判断已存储的哈希串是否需要按当前 Argon2id 参数重新哈希。
    pub fn needs_rehash(&self, stored: &str) -> bool {
        stale(stored, &self.params)
    }

    /// 已验过的密码在存储哈希的 m、t、p 与当前参数不同时按当前参数重新生成；生成失败返回 `None`。
    pub async fn upgrade(&self, password: &str, stored: &str) -> Option<String> {
        if !self.needs_rehash(stored) {
            return None;
        }
        let (password, params) = (password.to_owned(), self.params.clone());
        self.blocking(move || hash_blocking(&params, &password))
            .await
            .ok()?
            .ok()
    }

    async fn blocking<T: Send + 'static>(
        &self,
        work: impl FnOnce() -> T + Send + 'static,
    ) -> Result<T, AccountError> {
        let permit = self
            .permits
            .clone()
            .try_acquire_owned()
            .map_err(|_| AccountError::Unavailable)?;
        tokio::task::spawn_blocking(move || {
            let _permit = permit;
            work()
        })
        .await
        .map_err(|_| AccountError::Unavailable)
    }
}

fn hash_blocking(params: &PasswordParams, password: &str) -> Result<String, AccountError> {
    let hasher = Argon2::new(
        argon2::Algorithm::Argon2id,
        argon2::Version::V0x13,
        params.clone(),
    );
    let hash: PasswordHash = hasher
        .hash_password(password.as_bytes())
        .map_err(|_| AccountError::Unavailable)?;
    Ok(hash.to_string())
}

fn stale(hash: &str, current: &PasswordParams) -> bool {
    let Ok(parsed) = PasswordHash::new(hash) else {
        return false;
    };
    PasswordParams::try_from(&parsed).is_ok_and(|stored| {
        stored.m_cost() != current.m_cost()
            || stored.t_cost() != current.t_cost()
            || stored.p_cost() != current.p_cost()
    })
}

fn verify_blocking(password: &str, hash: &str) -> Result<bool, AccountError> {
    match Argon2::default().verify_password(password.as_bytes(), hash) {
        Ok(()) => Ok(true),
        Err(argon2::password_hash::Error::PasswordInvalid) => Ok(false),
        Err(_) => Err(AccountError::Unavailable),
    }
}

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

/// 随机安全戳生成与常量时间比对工具，零表耦合。
#[derive(Clone, Copy, Debug, Default)]
pub struct SecurityStamp;

impl SecurityStamp {
    /// 生成 128-bit 加密随机安全戳（32 位小写十六进制字符串）。
    pub fn generate() -> Result<String, AccountError> {
        random_bytes::<SECURITY_STAMP_BYTES>()
            .map(const_hex::encode)
            .ok_or(AccountError::Unavailable)
    }

    /// 常量时间比对两个安全戳是否一致。
    pub fn matches(expected: &str, actual: &str) -> bool {
        bool::from(expected.as_bytes().ct_eq(actual.as_bytes()))
    }
}

/// TOTP 密钥的落库加密接口。实现将密文绑定到用户 id，密文被挪到另一个账户行里无法解开。
/// 宿主默认实现见 `kxed_plugins::livecell::TotpVault`。
pub trait TotpSealer: Send + Sync + 'static {
    /// 加密 `plaintext` 并绑定 `user`；取不到系统随机数时返回 `None`。
    fn seal(&self, user: i64, plaintext: &[u8]) -> Option<String>;

    /// 格式不对、没有一把密钥对得上或绑定的账户不符时返回 `None`。
    fn open(&self, user: i64, sealed: &str) -> Option<Vec<u8>>;

    /// 解得开、但不是当前密钥的当前格式时，返回按当前密钥重新加密的结果；已是当前密钥的当前格式或解不开时返回 `None`。
    fn reseal(&self, user: i64, sealed: &str) -> Option<String>;
}

#[cfg(test)]
mod tests {
    use super::*;

    #[tokio::test]
    async fn password_hasher_quota_and_min_chars() {
        let params = PasswordParams::new(8, 1, 1, None).unwrap();
        let hasher = PasswordHasher::with_params_and_concurrency(params, 2).with_min_chars(6);
        assert!(matches!(
            hasher.hash("short").await,
            Err(AccountError::PasswordRejected)
        ));
        let held = hasher.permits.clone().try_acquire_many_owned(2).unwrap();
        assert!(matches!(
            hasher.hash("long-enough").await,
            Err(AccountError::Unavailable)
        ));
        assert!(matches!(
            hasher.verify("long-enough", None).await,
            Err(AccountError::Unavailable)
        ));
        drop(held);
        let hash = hasher.hash("long-enough").await.unwrap();
        assert_eq!(hasher.verify("long-enough", Some(&hash)).await, Ok(true));
        assert_eq!(hasher.verify("wrong-pass!", Some(&hash)).await, Ok(false));
        assert_eq!(hasher.verify("long-enough", None).await, Ok(false));
    }

    #[test]
    fn totp_engine_rfc_vectors_and_recovery_codes() {
        let secret = b"12345678901234567890";
        assert_eq!(TotpEngine::code_at(secret, 59 / STEP_SECONDS), "287082");
        assert_eq!(
            TotpEngine::code_at(secret, 1_111_111_109 / STEP_SECONDS),
            "081804"
        );
        let engine = TotpEngine::new("Acme Fly");
        let uri = engine.provisioning_uri("dave@acme", secret);
        assert_eq!(
            uri,
            "otpauth://totp/Acme%20Fly:dave%40acme?secret=GEZDGNBVGY3TQOJQGEZDGNBVGY3TQOJQ&issuer=Acme%20Fly&digits=6&period=30"
        );
        let codes = TotpEngine::generate_recovery_codes(RECOVERY_CODES).unwrap();
        assert_eq!(codes.len(), RECOVERY_CODES);
        let first = &codes[0];
        let salt = const_hex::decode(&first.salt_hex).unwrap();
        assert!(TotpEngine::matches_recovery_code(
            &salt,
            &first.digest_hex,
            &first.plaintext.to_uppercase()
        ));
        assert!(!TotpEngine::matches_recovery_code(
            &salt,
            &first.digest_hex,
            "00000-00000-00000-00000"
        ));
        let debug = format!("{first:?}");
        assert!(!debug.contains(&first.plaintext));
        assert!(!debug.contains(&first.digest_hex));
    }

    #[test]
    fn security_stamp_generates_unique_and_matches() {
        let a = SecurityStamp::generate().unwrap();
        let b = SecurityStamp::generate().unwrap();
        assert_eq!(a.len(), 32);
        assert_ne!(a, b);
        assert!(SecurityStamp::matches(&a, &a));
        assert!(!SecurityStamp::matches(&a, &b));
    }
}
