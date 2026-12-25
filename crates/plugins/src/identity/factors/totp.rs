//! TOTP 与 8 个一次性恢复码因子：复用 `AppKeyRing` + AAD 加密落库 `secret_enc`、`last_step` 原子防重放。

use crate::auth::{TotpSecret, hash_recovery_code, matches_recovery_code, recovery_codes};
use crate::identity::config::TotpRuleConfig;
use crate::identity::error::IdentityError;
use kxed_core::SecretString;
use kxed_core::crypto::{AppKeyRing, decrypt_secret_with_aad};

/// TOTP 密钥与一次性恢复码核心密码学操作器（带 AAD 绑定主体 `user_id`）。
#[derive(Clone)]
pub struct TotpFactor {
    config: TotpRuleConfig,
    keyring: AppKeyRing,
}

impl TotpFactor {
    pub fn new(config: TotpRuleConfig, keyring: AppKeyRing) -> Self {
        Self { config, keyring }
    }

    pub fn config(&self) -> &TotpRuleConfig {
        &self.config
    }

    /// 构造与主体绑定的 AAD 上下文，防止跨账号替换 `secret_enc` 密文。
    pub fn aad_for_user(user_id: i64) -> String {
        format!("kxed.identity.totp.v1:user:{user_id}")
    }

    /// 生成新 TOTP 密钥、二维码 URI、AAD 密文与指定数量的一次性恢复码（明文 + 加盐摘要）。
    #[allow(clippy::type_complexity)]
    pub fn generate_enrollment(
        &self,
        user_id: i64,
        account_label: &str,
    ) -> Result<(SecretString, String, String, Vec<(String, String)>), IdentityError> {
        if !self.config.enabled {
            return Err(IdentityError::FeatureDisabled("totp".to_owned()));
        }
        let secret =
            TotpSecret::generate().map_err(|err| IdentityError::unavailable(err.to_string()))?;
        let base32 = secret.base32();
        let uri = secret.provisioning_uri(&self.config.issuer, account_label);
        let secret_enc = self.encrypt_base32(user_id, &base32)?;
        let raw_codes = recovery_codes(self.config.recovery_code_count)
            .map_err(|err| IdentityError::unavailable(err.to_string()))?;
        let mut pairs = Vec::with_capacity(raw_codes.len());
        for raw in raw_codes {
            let digest = hash_recovery_code(&raw)
                .map_err(|err| IdentityError::unavailable(err.to_string()))?
                .ok_or_else(|| IdentityError::unavailable("failed to hash recovery code"))?;
            pairs.push((raw, digest));
        }
        Ok((SecretString::from(base32), uri, secret_enc, pairs))
    }

    /// 将原始 20 字节 TOTP 密钥加密为 `secret_enc`（适配存量导入与 Fly `import_totp`）。
    pub fn encrypt_raw_bytes(
        &self,
        user_id: i64,
        raw_secret: &[u8],
    ) -> Result<String, IdentityError> {
        let secret = TotpSecret::from_bytes(raw_secret)
            .map_err(|_| IdentityError::invalid_input("totp_secret", "must be 20 raw bytes"))?;
        self.encrypt_base32(user_id, &secret.base32())
    }

    /// 使用当前主密钥和用户 AAD 加密 Base32 TOTP 密钥。
    pub fn encrypt_base32(&self, user_id: i64, base32: &str) -> Result<String, IdentityError> {
        let aad = Self::aad_for_user(user_id);
        self.keyring
            .encrypt_secret_with_aad(base32, aad.as_bytes())
            .map_err(|err| IdentityError::unavailable(format!("totp encrypt failed: {err}")))
    }

    /// 使用主密钥或历史轮换密钥解密 `secret_enc` 为 [`TotpSecret`]（自动兼容存量旧 Fly `TotpVault` 密文）。
    pub fn decrypt_secret(
        &self,
        user_id: i64,
        secret_enc: &str,
    ) -> Result<TotpSecret, IdentityError> {
        let aad = Self::aad_for_user(user_id);
        if let Ok(base32) = self
            .keyring
            .decrypt_secret_with_aad(secret_enc, aad.as_bytes())
        {
            return TotpSecret::from_base32(&base32).map_err(|_| {
                IdentityError::Configuration("corrupt stored totp secret".to_owned())
            });
        }
        if let Some(secret) = self.decrypt_legacy_fly(user_id, secret_enc) {
            return Ok(secret);
        }
        Err(IdentityError::Configuration(
            "cannot decrypt stored totp secret".to_owned(),
        ))
    }

    fn decrypt_legacy_fly(&self, user_id: i64, secret_enc: &str) -> Option<TotpSecret> {
        let purpose = format!("fly totp:{user_id}");
        for key in self.keyring.all() {
            let crypto = kxed_core::crypto::Crypto::new(key.clone());
            if let Ok(raw) = crypto.decrypt(&purpose, secret_enc) {
                if let Ok(secret) = TotpSecret::from_bytes(&raw) {
                    return Some(secret);
                }
            }
        }
        None
    }

    /// 校验 6 位 TOTP 验证码，严格要求命中的时间步大于 `last_step`（防重放）。
    pub fn verify_code(
        &self,
        user_id: i64,
        secret_enc: &str,
        code: &str,
        unix_secs: i64,
        last_step: Option<i64>,
    ) -> Result<Option<i64>, IdentityError> {
        let secret = self.decrypt_secret(user_id, secret_enc)?;
        Ok(secret.verify(code, unix_secs, last_step))
    }

    /// 仅用当前主密钥判断密文是否已为新 AAD 格式；若为旧密钥密文或存量旧 Fly 密文，则自动重加密返回 `Some(new_enc)`。
    pub fn rekey_if_needed(
        &self,
        user_id: i64,
        secret_enc: &str,
    ) -> Result<Option<String>, IdentityError> {
        let aad = Self::aad_for_user(user_id);
        if decrypt_secret_with_aad(self.keyring.current(), secret_enc, aad.as_bytes()).is_ok() {
            return Ok(None);
        }
        let secret = self
            .decrypt_secret(user_id, secret_enc)
            .map_err(|_| IdentityError::Configuration("unreadable totp ciphertext".to_owned()))?;
        let reencrypted = self.encrypt_base32(user_id, &secret.base32())?;
        Ok(Some(reencrypted))
    }

    /// 常量时间比对恢复码明文与加盐摘要。
    pub fn matches_recovery(&self, raw_code: &str, stored_digest: &str) -> bool {
        matches_recovery_code(raw_code, stored_digest)
    }

    /// 重新生成一批恢复码（明文 + 摘要对）。
    pub fn generate_recovery_codes(&self) -> Result<Vec<(String, String)>, IdentityError> {
        let raw_codes = recovery_codes(self.config.recovery_code_count)
            .map_err(|err| IdentityError::unavailable(err.to_string()))?;
        let mut pairs = Vec::with_capacity(raw_codes.len());
        for raw in raw_codes {
            let digest = hash_recovery_code(&raw)
                .map_err(|err| IdentityError::unavailable(err.to_string()))?
                .ok_or_else(|| IdentityError::unavailable("failed to hash recovery code"))?;
            pairs.push((raw, digest));
        }
        Ok(pairs)
    }
}
