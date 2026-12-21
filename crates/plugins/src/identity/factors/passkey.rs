//! Passkey（WebAuthn / FIDO2）因子：按 Realm 独立 RP ID、CAS Challenge、sign_count 防克隆与 `PasskeyStore` 适配。

use crate::identity::compat::{generate_opaque_token, hash_token, UtcTimestamp};
use crate::identity::config::{PasskeyRealmConfig, PasskeyRuleConfig};
use crate::identity::error::IdentityError;
use base64::Engine;
use kxed_core::ExposeSecret;
use parking_lot::Mutex;
use serde::{Deserialize, Serialize};
use std::collections::HashMap;
use std::sync::Arc;
use std::time::Duration;

/// 服务端暂存的一次性 WebAuthn 挑战记录（生产建议通过共享缓存 CAS 存储）。
#[derive(Clone, Debug, Serialize, Deserialize)]
pub struct PasskeyChallengeRecord {
    pub realm_id: String,
    pub rp_id: String,
    pub user_id: Option<i64>,
    pub challenge_b64: String,
    pub state_json: String,
    pub expires_at: UtcTimestamp,
}

/// 发起 Passkey 注册结果。
#[derive(Clone, Debug, Serialize, Deserialize)]
pub struct PasskeyStartRegisterOutput {
    pub challenge_id: String,
    pub rp_id: String,
    pub rp_name: String,
    pub challenge_b64: String,
    pub options_json: String,
    pub expires_at: UtcTimestamp,
}

/// 完成 Passkey 注册输入。
#[derive(Clone, Debug, Serialize, Deserialize)]
pub struct PasskeyFinishRegisterInput {
    pub challenge_id: String,
    pub label: String,
    pub credential_id_b64: String,
    pub passkey_json: String,
    #[serde(default)]
    pub transports: Vec<String>,
    pub sign_count: u32,
    pub aaguid: Option<String>,
}

/// 发起 Passkey 登录结果（支持 Discoverable 无用户名一键登录与指定主体登录）。
#[derive(Clone, Debug, Serialize, Deserialize)]
pub struct PasskeyStartLoginOutput {
    pub challenge_id: String,
    pub rp_id: String,
    pub challenge_b64: String,
    pub allow_credential_ids: Vec<String>,
    pub expires_at: UtcTimestamp,
}

/// 完成 Passkey 登录输入（含设备返回的最新 `sign_count` 用于防克隆检测）。
#[derive(Clone, Debug, Serialize, Deserialize)]
pub struct PasskeyFinishLoginInput {
    pub challenge_id: String,
    pub credential_id_b64: String,
    pub new_sign_count: u32,
    pub updated_passkey_json: Option<String>,
}

/// Passkey 挑战与防克隆校验核心实现（按 Realm 独立 RP ID）。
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

    /// 发起 Passkey 注册并写入一次性挑战（5 分钟 TTL + CAS 单次消费）。
    pub fn start_register(
        &self,
        realm: &PasskeyRealmConfig,
        realm_id: &str,
        user_id: i64,
        existing_count: usize,
        state_json: String,
    ) -> Result<PasskeyStartRegisterOutput, IdentityError> {
        if !self.rule.enabled {
            return Err(IdentityError::FeatureDisabled("passkey".to_owned()));
        }
        if existing_count >= self.rule.max_per_user {
            return Err(IdentityError::Conflict(format!(
                "passkey limit reached (max {})",
                self.rule.max_per_user
            )));
        }
        let (challenge_id, challenge_hash) =
            generate_opaque_token(None).map_err(IdentityError::unavailable)?;
        let raw_challenge = kxed_utils::crypto::random_bytes(32)
            .map_err(|err| IdentityError::unavailable(err.to_string()))?;
        let challenge_b64 = base64::engine::general_purpose::URL_SAFE_NO_PAD.encode(raw_challenge);
        let now = UtcTimestamp::now();
        let expires_at = now.checked_add(Duration::from_secs(self.rule.challenge_ttl_secs));
        let rp_name = realm.rp_name.clone().unwrap_or_else(|| realm.rp_id.clone());

        let mut guard = self.challenges.lock();
        guard.retain(|_, r| r.expires_at > now);
        guard.insert(
            challenge_hash,
            PasskeyChallengeRecord {
                realm_id: realm_id.to_owned(),
                rp_id: realm.rp_id.clone(),
                user_id: Some(user_id),
                challenge_b64: challenge_b64.clone(),
                state_json: state_json.clone(),
                expires_at,
            },
        );
        Ok(PasskeyStartRegisterOutput {
            challenge_id: challenge_id.expose_secret().to_owned(),
            rp_id: realm.rp_id.clone(),
            rp_name,
            challenge_b64,
            options_json: state_json,
            expires_at,
        })
    }

    /// 发起 Passkey 登录挑战（`user_id = None` 表示 Discoverable 无用户名登录）。
    pub fn start_login(
        &self,
        realm: &PasskeyRealmConfig,
        realm_id: &str,
        user_id: Option<i64>,
        allow_credential_ids: Vec<String>,
    ) -> Result<PasskeyStartLoginOutput, IdentityError> {
        if !self.rule.enabled {
            return Err(IdentityError::FeatureDisabled("passkey".to_owned()));
        }
        let (challenge_id, challenge_hash) =
            generate_opaque_token(None).map_err(IdentityError::unavailable)?;
        let raw_challenge = kxed_utils::crypto::random_bytes(32)
            .map_err(|err| IdentityError::unavailable(err.to_string()))?;
        let challenge_b64 = base64::engine::general_purpose::URL_SAFE_NO_PAD.encode(raw_challenge);
        let now = UtcTimestamp::now();
        let expires_at = now.checked_add(Duration::from_secs(self.rule.challenge_ttl_secs));

        let mut guard = self.challenges.lock();
        guard.retain(|_, r| r.expires_at > now);
        guard.insert(
            challenge_hash,
            PasskeyChallengeRecord {
                realm_id: realm_id.to_owned(),
                rp_id: realm.rp_id.clone(),
                user_id,
                challenge_b64: challenge_b64.clone(),
                state_json: String::new(),
                expires_at,
            },
        );
        Ok(PasskeyStartLoginOutput {
            challenge_id: challenge_id.expose_secret().to_owned(),
            rp_id: realm.rp_id.clone(),
            challenge_b64,
            allow_credential_ids,
            expires_at,
        })
    }

    /// 原子 CAS 消费一次性 WebAuthn 挑战（防重放）。
    pub fn consume_challenge(
        &self,
        challenge_id: &str,
        expected_realm_id: &str,
    ) -> Result<PasskeyChallengeRecord, IdentityError> {
        let key = hash_token(challenge_id.trim());
        let now = UtcTimestamp::now();
        let removed = self.challenges.lock().remove(&key);
        let Some(record) = removed else {
            return Err(IdentityError::InvalidChallenge);
        };
        if now >= record.expires_at || record.realm_id != expected_realm_id {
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

    /// 解码 Base64URL `credential_id` 并计算 SHA-256 `lookup_hash`。
    pub fn lookup_hash_from_b64(credential_id_b64: &str) -> Result<String, IdentityError> {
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
        Ok(Self::lookup_hash_from_bytes(&bytes))
    }
}
