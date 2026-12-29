//! Passkey（WebAuthn / FIDO2）因子：一次性挑战、每账号上限与 sign_count 防克隆。签名核对见 [`super::PasskeyVerifier`]。

use super::passkey_verifier::PasskeyCeremony;
use crate::identity::compat::{UtcTimestamp, generate_opaque_token, hash_token};
use crate::identity::config::PasskeyRuleConfig;
use crate::identity::error::IdentityError;
use base64::Engine;
use kxed_core::ExposeSecret;
use parking_lot::Mutex;
use serde::{Deserialize, Serialize};
use serde_json::Value;
use std::collections::HashMap;
use std::sync::Arc;
use std::time::Duration;

/// 服务端暂存的一次性挑战。登记时 `user_id` 是要登记的账号，登录时为 `None`，两种挑战不能混用。
#[derive(Clone, Debug)]
pub struct PasskeyChallengeRecord {
    pub realm_id: String,
    pub user_id: Option<i64>,
    pub state_json: String,
    pub expires_at: UtcTimestamp,
}

/// 发起登记或登录的结果。`options` 原样交给浏览器的 `navigator.credentials`。
#[derive(Clone, Debug, Serialize)]
pub struct PasskeyStartOutput {
    pub challenge_id: String,
    pub options: Value,
    pub expires_at: UtcTimestamp,
}

/// 完成登记的输入。`credential` 是浏览器返回的 `PublicKeyCredential` JSON。
#[derive(Clone, Debug, Deserialize)]
pub struct PasskeyFinishRegisterInput {
    pub challenge_id: String,
    pub label: String,
    pub credential: Value,
}

/// 完成登录的输入。`credential` 是浏览器返回的 `PublicKeyCredential` JSON。
#[derive(Clone, Debug, Deserialize)]
pub struct PasskeyFinishLoginInput {
    pub challenge_id: String,
    pub credential: Value,
}

impl PasskeyFinishLoginInput {
    /// 响应自报的凭据 id，只用来找到存储的公钥。
    pub(in crate::identity) fn claimed_credential_id(&self) -> Result<Vec<u8>, IdentityError> {
        let raw = self.credential["rawId"].as_str().unwrap_or_default();
        PasskeyFactor::decode_credential_id(raw)
    }
}

/// Passkey 挑战与防克隆校验核心实现。
#[derive(Clone)]
pub struct PasskeyFactor {
    rule: PasskeyRuleConfig,
    challenges: Arc<Mutex<HashMap<String, PasskeyChallengeRecord>>>,
}

impl PasskeyFactor {
    pub fn new(rule: PasskeyRuleConfig) -> Self {
        Self {
            rule,
            challenges: Arc::new(Mutex::new(HashMap::new())),
        }
    }

    pub fn rule(&self) -> &PasskeyRuleConfig {
        &self.rule
    }

    /// 检查账号还能不能再登记一把 Passkey。
    pub fn ensure_below_limit(&self, existing_count: usize) -> Result<(), IdentityError> {
        if existing_count >= self.rule.max_per_user {
            return Err(IdentityError::Conflict(format!(
                "passkey limit reached (max {})",
                self.rule.max_per_user
            )));
        }
        Ok(())
    }

    /// 暂存验证器给出的挑战状态，换成一次性的 `challenge_id`。登录挑战的 `user_id` 传 `None`。
    pub fn store_challenge(
        &self,
        realm_id: &str,
        user_id: Option<i64>,
        ceremony: PasskeyCeremony,
    ) -> Result<PasskeyStartOutput, IdentityError> {
        if !self.rule.enabled {
            return Err(IdentityError::FeatureDisabled("passkey".to_owned()));
        }
        let (challenge_id, challenge_hash) =
            generate_opaque_token(None).map_err(IdentityError::unavailable)?;
        let now = UtcTimestamp::now();
        let expires_at = now.checked_add(Duration::from_secs(self.rule.challenge_ttl_secs));

        let mut guard = self.challenges.lock();
        guard.retain(|_, r| r.expires_at > now);
        guard.insert(
            challenge_hash,
            PasskeyChallengeRecord {
                realm_id: realm_id.to_owned(),
                user_id,
                state_json: ceremony.state_json,
                expires_at,
            },
        );
        Ok(PasskeyStartOutput {
            challenge_id: challenge_id.expose_secret().to_owned(),
            options: ceremony.options,
            expires_at,
        })
    }

    /// 原子 CAS 消费一次性 WebAuthn 挑战（防重放）；Realm 或 `user_id` 与发起时不同即拒绝。
    pub fn consume_challenge(
        &self,
        challenge_id: &str,
        expected_realm_id: &str,
        expected_user_id: Option<i64>,
    ) -> Result<PasskeyChallengeRecord, IdentityError> {
        let key = hash_token(challenge_id.trim());
        let now = UtcTimestamp::now();
        let removed = self.challenges.lock().remove(&key);
        let Some(record) = removed else {
            return Err(IdentityError::InvalidChallenge);
        };
        if now >= record.expires_at
            || record.realm_id != expected_realm_id
            || record.user_id != expected_user_id
        {
            return Err(IdentityError::InvalidChallenge);
        }
        Ok(record)
    }

    /// WebAuthn 规范 `sign_count` 防克隆检测：若已有非零计数器且新计数未严格递增，拒绝登录。
    pub fn verify_sign_count(previous: u32, incoming: u32) -> Result<u32, IdentityError> {
        if previous > 0 && incoming <= previous {
            return Err(IdentityError::Unauthenticated(
                "passkey sign_count regression detected (possible cloned authenticator)".to_owned(),
            ));
        }
        Ok(incoming.max(previous))
    }

    /// 计算原始 `credential_id` 字节的 SHA-256 `lookup_hash`。
    pub fn lookup_hash_from_bytes(credential_id: &[u8]) -> String {
        kxed_utils::crypto::sha256_hex(credential_id)
    }

    /// 解码 Base64URL `credential_id` 并核对长度。
    pub fn decode_credential_id(credential_id_b64: &str) -> Result<Vec<u8>, IdentityError> {
        let bytes = base64::engine::general_purpose::URL_SAFE_NO_PAD
            .decode(credential_id_b64.trim())
            .or_else(|_| base64::engine::general_purpose::STANDARD.decode(credential_id_b64.trim()))
            .map_err(|_| {
                IdentityError::invalid_input("credential_id_b64", "invalid base64 credential_id")
            })?;
        if bytes.is_empty() || bytes.len() > 1024 {
            return Err(IdentityError::invalid_input(
                "credential_id_b64",
                "credential_id length out of bounds",
            ));
        }
        Ok(bytes)
    }
}
