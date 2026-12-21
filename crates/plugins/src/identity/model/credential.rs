//! `<p>_user_credentials` 认证凭据表模型与零机密公开视图（强制保障密码/TOTP/PIN/恢复码 `lookup_hash` 恒为 `None`）。

use super::snowflake_str;
use crate::identity::compat::UtcTimestamp;
use serde::{Deserialize, Serialize};
use std::fmt;

/// 认证凭据类型枚举。
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum CredentialType {
    Password,
    Totp,
    Passkey,
    WithdrawalPin,
    RecoveryCode,
    ApiKey,
}

impl CredentialType {
    pub const fn as_str(self) -> &'static str {
        match self {
            Self::Password => "password",
            Self::Totp => "totp",
            Self::Passkey => "passkey",
            Self::WithdrawalPin => "withdrawal_pin",
            Self::RecoveryCode => "recovery_code",
            Self::ApiKey => "api_key",
        }
    }

    pub fn parse(raw: &str) -> Option<Self> {
        match raw {
            "password" => Some(Self::Password),
            "totp" => Some(Self::Totp),
            "passkey" => Some(Self::Passkey),
            "withdrawal_pin" => Some(Self::WithdrawalPin),
            "recovery_code" => Some(Self::RecoveryCode),
            "api_key" => Some(Self::ApiKey),
            _ => None,
        }
    }

    /// 是否为单实例凭据（同一用户同时仅允许一条生效，写入 `active_singleton_key`）。
    pub const fn is_singleton(self) -> bool {
        matches!(self, Self::Password | Self::Totp | Self::WithdrawalPin)
    }

    /// 是否允许写入 `lookup_hash` 唯一反查索引；密码/TOTP/PIN/恢复码恒为 `false`。
    pub const fn allows_lookup_hash(self) -> bool {
        matches!(self, Self::ApiKey | Self::Passkey)
    }
}

/// 凭据状态枚举。
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum CredentialStatus {
    Pending,
    Active,
    Consumed,
    Revoked,
}

impl CredentialStatus {
    pub const fn as_str(self) -> &'static str {
        match self {
            Self::Pending => "pending",
            Self::Active => "active",
            Self::Consumed => "consumed",
            Self::Revoked => "revoked",
        }
    }

    pub fn parse(raw: &str) -> Option<Self> {
        match raw {
            "pending" => Some(Self::Pending),
            "active" => Some(Self::Active),
            "consumed" => Some(Self::Consumed),
            "revoked" => Some(Self::Revoked),
            _ => None,
        }
    }
}

/// `<p>_user_credentials` 持久化记录；`Debug` 自动脱敏 `secret_hash` 与 `secret_enc`。
#[derive(Clone, PartialEq, Eq)]
pub struct UserCredential {
    pub id: i64,
    pub user_id: i64,
    pub credential_type: CredentialType,
    pub label: Option<String>,
    pub key_prefix: Option<String>,
    pub secret_hash: Option<String>,
    pub secret_enc: Option<String>,
    pub public_data_json: Option<String>,
    pub status: CredentialStatus,
    pub is_must_rotate: bool,
    pub active_singleton_key: Option<String>,
    pub lookup_hash: Option<String>,
    pub last_used_at: Option<UtcTimestamp>,
    pub expires_at: Option<UtcTimestamp>,
    pub revoked_at: Option<UtcTimestamp>,
    pub created_at: UtcTimestamp,
    pub created_by_id: Option<i64>,
    pub created_by_type: Option<String>,
    pub updated_at: UtcTimestamp,
    pub updated_by_id: Option<i64>,
    pub updated_by_type: Option<String>,
    pub deleted_at: Option<UtcTimestamp>,
    pub deleted_by_id: Option<i64>,
    pub deleted_by_type: Option<String>,
}

impl UserCredential {
    /// 生成单实例凭据生效占位键 `<user_id>:<credential_type>`。
    pub fn make_singleton_key(user_id: i64, credential_type: CredentialType) -> Option<String> {
        credential_type
            .is_singleton()
            .then(|| format!("{user_id}:{}", credential_type.as_str()))
    }

    /// 校验核心安全不变量：密码/TOTP/PIN/恢复码严禁写入 `lookup_hash`。
    pub fn assert_lookup_invariant(&self) -> Result<(), &'static str> {
        if !self.credential_type.allows_lookup_hash() && self.lookup_hash.is_some() {
            return Err("lookup_hash must be NULL for password/totp/withdrawal_pin/recovery_code");
        }
        Ok(())
    }

    /// 转换为零机密公开视图（绝不暴露 `secret_hash` / `secret_enc` / `lookup_hash`）。
    pub fn to_view(&self) -> UserCredentialView {
        let abilities = if self.credential_type == CredentialType::ApiKey {
            self.public_data_json
                .as_deref()
                .and_then(|json| serde_json::from_str::<ApiKeyMeta>(json).ok())
                .map(|meta| meta.abilities)
        } else {
            None
        };
        UserCredentialView {
            id: self.id,
            user_id: self.user_id,
            credential_type: self.credential_type,
            label: self.label.clone(),
            key_prefix: self.key_prefix.clone(),
            status: self.status,
            is_must_rotate: self.is_must_rotate,
            abilities,
            last_used_at: self.last_used_at,
            expires_at: self.expires_at,
            created_at: self.created_at,
        }
    }
}

impl fmt::Debug for UserCredential {
    fn fmt(&self, formatter: &mut fmt::Formatter<'_>) -> fmt::Result {
        formatter
            .debug_struct("UserCredential")
            .field("id", &self.id)
            .field("user_id", &self.user_id)
            .field("credential_type", &self.credential_type)
            .field("label", &self.label)
            .field("key_prefix", &self.key_prefix)
            .field(
                "secret_hash",
                &self.secret_hash.as_ref().map(|_| "[REDACTED]"),
            )
            .field(
                "secret_enc",
                &self.secret_enc.as_ref().map(|_| "[REDACTED]"),
            )
            .field("status", &self.status)
            .field("is_must_rotate", &self.is_must_rotate)
            .field("expires_at", &self.expires_at)
            .finish()
    }
}

/// API Key / PAT 存入 `public_data_json` 的非机密元数据。
#[derive(Clone, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
pub struct ApiKeyMeta {
    #[serde(default)]
    pub abilities: Vec<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub tenant_id: Option<String>,
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub allowed_cidrs: Vec<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub rate_limit_per_min: Option<u32>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub on_behalf_of_allowed: Option<bool>,
}

/// Passkey 存入 `public_data_json` 的非机密公钥与防克隆元数据。
#[derive(Clone, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
pub struct PasskeyMeta {
    pub credential_id_b64: String,
    pub passkey_json: String,
    #[serde(default)]
    pub transports: Vec<String>,
    #[serde(default)]
    pub sign_count: u32,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub aaguid: Option<String>,
}

/// TOTP 存入 `public_data_json` 的防重放步长元数据。
#[derive(Clone, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
pub struct TotpMeta {
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub last_step: Option<i64>,
}

/// 对外公开的凭据摘要视图，物理隔离一切哈希、密文与反查键。
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct UserCredentialView {
    #[serde(with = "snowflake_str")]
    pub id: i64,
    #[serde(with = "snowflake_str")]
    pub user_id: i64,
    pub credential_type: CredentialType,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub label: Option<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub key_prefix: Option<String>,
    pub status: CredentialStatus,
    pub is_must_rotate: bool,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub abilities: Option<Vec<String>>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub last_used_at: Option<UtcTimestamp>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub expires_at: Option<UtcTimestamp>,
    pub created_at: UtcTimestamp,
}
