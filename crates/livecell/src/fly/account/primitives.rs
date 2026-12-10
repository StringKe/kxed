//! 零表耦合的账户安全原语，供自建业务用户表复用：涵盖 Argon2id 密码哈希（[`PasswordHasher`]）、TOTP 与恢复码（[`TotpEngine`]）、安全戳（[`SecurityStamp`]）与密钥加密抽象（[`TotpSealer`]）。

pub use super::password::{
    default_password_concurrency, PasswordHasher, PasswordParams, MAX_PASSWORD_BYTES,
    MIN_PASSWORD_CHARS,
};
pub use super::totp::{
    totp_code, RecoveryCodeEntry, TotpEngine, RECOVERY_CODES, RECOVERY_CODE_BYTES,
    RECOVERY_SALT_BYTES, STEP_SECONDS, TOTP_SECRET_BYTES,
};

use super::AccountError;
use subtle::ConstantTimeEq;

/// 随机安全戳字节数（128 bit）。
pub const SECURITY_STAMP_BYTES: usize = 16;

/// 取系统加密安全随机字节；取不到系统随机数时返回 `None`，绝不回退弱随机。
pub(crate) fn random_bytes<const N: usize>() -> Option<[u8; N]> {
    let mut bytes = [0u8; N];
    getrandom::fill(&mut bytes).ok()?;
    Some(bytes)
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
