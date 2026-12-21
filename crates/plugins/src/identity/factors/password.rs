//! 密码与提现 PIN 因子：Argon2id 哈希/校验、自动参数升级、`DUMMY_HASH` 恒定耗时防枚举与策略校验。

use crate::identity::config::{PasswordPolicy, WithdrawalPinPolicy};
use crate::identity::error::IdentityError;
use argon2::{Algorithm, Argon2, Params, PasswordHash, PasswordHasher, PasswordVerifier, Version};
use kxed_core::{ExposeSecret, SecretString};
use std::sync::OnceLock;

/// 密码校验结果：指示是否通过以及是否需要自动升级到当前 Argon2id 工作参数。
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct PasswordVerifyResult {
    pub matched: bool,
    pub needs_rehash: bool,
}

/// 密码与提现 PIN 核心运算器（纯无状态，支持按策略参数运算与自动升级）。
#[derive(Clone, Debug)]
pub struct PasswordFactor {
    policy: PasswordPolicy,
    pin_policy: WithdrawalPinPolicy,
}

impl PasswordFactor {
    pub fn new(policy: PasswordPolicy, pin_policy: WithdrawalPinPolicy) -> Self {
        Self { policy, pin_policy }
    }

    pub fn policy(&self) -> &PasswordPolicy {
        &self.policy
    }

    pub fn pin_policy(&self) -> &WithdrawalPinPolicy {
        &self.pin_policy
    }

    /// 校验密码强度并生成当前策略参数对应的 Argon2id v19 PHC 哈希。
    pub fn hash_password(&self, raw: &SecretString) -> Result<String, IdentityError> {
        self.policy.check(raw.expose_secret())?;
        self.hash_argon2(raw.expose_secret())
    }

    /// 按已有 PHC 哈希校验明文密码；当 `stored_hash` 为 `None` 时执行 `DUMMY_HASH` 等耗时校验防枚举。
    pub fn verify_password_or_dummy(
        &self,
        raw: &SecretString,
        stored_hash: Option<&str>,
    ) -> Result<PasswordVerifyResult, IdentityError> {
        let secret = raw.expose_secret();
        if secret.len() > self.policy.max_bytes {
            return Err(IdentityError::PasswordPolicyViolation {
                min_length: self.policy.min_length,
                reason: format!("password exceeds max {} bytes", self.policy.max_bytes),
            });
        }
        let Some(encoded) = stored_hash else {
            let dummy = dummy_hash(&self.policy);
            let _ = verify_encoded(secret, dummy);
            return Ok(PasswordVerifyResult {
                matched: false,
                needs_rehash: false,
            });
        };
        let parsed = PasswordHash::new(encoded)
            .map_err(|_| IdentityError::Configuration("corrupt stored password hash".to_owned()))?;
        if parsed.algorithm.as_str() != "argon2id" || parsed.version != Some(19) {
            return Err(IdentityError::Configuration(
                "unsupported password hash algorithm".to_owned(),
            ));
        }
        let matched = Argon2::default()
            .verify_password(secret.as_bytes(), &parsed)
            .is_ok();
        let needs_rehash = matched && needs_param_upgrade(&parsed, &self.policy);
        Ok(PasswordVerifyResult {
            matched,
            needs_rehash,
        })
    }

    /// 校验提现 PIN 格式（纯数字且长度严格等于 `digits`）并生成 Argon2id 哈希。
    pub fn hash_withdrawal_pin(&self, pin: &SecretString) -> Result<String, IdentityError> {
        if !self.pin_policy.enabled {
            return Err(IdentityError::FeatureDisabled("withdrawal_pin".to_owned()));
        }
        let text = pin.expose_secret().trim();
        if text.len() != self.pin_policy.digits || !text.bytes().all(|b| b.is_ascii_digit()) {
            return Err(IdentityError::invalid_input(
                "withdrawal_pin",
                format!(
                    "withdrawal pin must be {} ASCII digits",
                    self.pin_policy.digits
                ),
            ));
        }
        self.hash_argon2(text)
    }

    /// 校验提现 PIN 是否匹配已存哈希。
    pub fn verify_withdrawal_pin(
        &self,
        pin: &SecretString,
        stored_hash: Option<&str>,
    ) -> Result<bool, IdentityError> {
        if !self.pin_policy.enabled {
            return Err(IdentityError::FeatureDisabled("withdrawal_pin".to_owned()));
        }
        let text = pin.expose_secret().trim();
        let Some(encoded) = stored_hash else {
            let _ = verify_encoded(text, dummy_hash(&self.policy));
            return Ok(false);
        };
        Ok(verify_encoded(text, encoded))
    }

    fn hash_argon2(&self, raw: &str) -> Result<String, IdentityError> {
        let params = build_params(&self.policy)?;
        Argon2::new(Algorithm::Argon2id, Version::V0x13, params)
            .hash_password(raw.as_bytes())
            .map(|h| h.to_string())
            .map_err(|err| IdentityError::unavailable(format!("argon2 hash failed: {err}")))
    }
}

fn build_params(policy: &PasswordPolicy) -> Result<Params, IdentityError> {
    Params::new(
        policy.argon2_memory_kib,
        policy.argon2_iterations,
        policy.argon2_parallelism,
        None,
    )
    .map_err(|err| IdentityError::Configuration(format!("invalid argon2 params: {err}")))
}

fn needs_param_upgrade(parsed: &PasswordHash, policy: &PasswordPolicy) -> bool {
    let Ok(existing) = Params::try_from(parsed) else {
        return true;
    };
    existing.m_cost() != policy.argon2_memory_kib
        || existing.t_cost() != policy.argon2_iterations
        || existing.p_cost() != policy.argon2_parallelism
}

fn verify_encoded(raw: &str, encoded: &str) -> bool {
    let Ok(parsed) = PasswordHash::new(encoded) else {
        return false;
    };
    Argon2::default()
        .verify_password(raw.as_bytes(), &parsed)
        .is_ok()
}

/// 进程级惰性初始化的合法 Argon2id 占位哈希，避免账号不存在时跳过密码运算暴露计时侧信道。
fn dummy_hash(policy: &PasswordPolicy) -> &'static str {
    static DUMMY: OnceLock<String> = OnceLock::new();
    DUMMY
        .get_or_init(|| {
            let params = Params::new(
                policy.argon2_memory_kib.min(19_456),
                policy.argon2_iterations.min(2),
                1,
                None,
            )
            .unwrap_or_default();
            Argon2::new(Algorithm::Argon2id, Version::V0x13, params)
                .hash_password(b"kxed-identity-dummy-timing-placeholder")
                .map(|h| h.to_string())
                .unwrap_or_default()
        })
        .as_str()
}
