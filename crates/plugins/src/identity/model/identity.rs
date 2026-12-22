//! `<p>_user_identities` 识别标识表模型与公开视图（严禁存放任何密码、TOTP、Passkey 或令牌）。

use super::snowflake_str;
use crate::identity::compat::UtcTimestamp;
use crate::identity::normalize::mask_identifier;
use serde::{Deserialize, Serialize};
use std::fmt;

/// 识别标识类型（可扩展 `oidc:<provider>` 与 `external:<platform>:<site>`）。
#[derive(Clone, Debug, PartialEq, Eq, Hash, PartialOrd, Ord)]
pub enum IdentityType {
    Phone,
    Email,
    Username,
    EmployeeNo,
    Google,
    Apple,
    Facebook,
    Telegram,
    Oidc(String),
    External { platform: String, site: String },
}

impl IdentityType {
    /// 是否为需要外部归属确认（验证码或第三方登录）的标识类型；未验证前不能用于登录或声明 `*_verified`。
    pub const fn requires_ownership_verification(&self) -> bool {
        !matches!(self, Self::Username | Self::EmployeeNo)
    }

    /// 转换为落库字符串（最长 32 字符）。
    pub fn as_db_str(&self) -> String {
        match self {
            Self::Phone => "phone".to_owned(),
            Self::Email => "email".to_owned(),
            Self::Username => "username".to_owned(),
            Self::EmployeeNo => "employee_no".to_owned(),
            Self::Google => "google".to_owned(),
            Self::Apple => "apple".to_owned(),
            Self::Facebook => "facebook".to_owned(),
            Self::Telegram => "telegram".to_owned(),
            Self::Oidc(provider) => format!("oidc:{provider}"),
            Self::External { platform, site } => format!("external:{platform}:{site}"),
        }
    }

    /// 从落库字符串解析识别标识类型。
    pub fn parse(raw: &str) -> Option<Self> {
        match raw {
            "phone" => Some(Self::Phone),
            "email" => Some(Self::Email),
            "username" => Some(Self::Username),
            "employee_no" => Some(Self::EmployeeNo),
            "google" => Some(Self::Google),
            "apple" => Some(Self::Apple),
            "facebook" => Some(Self::Facebook),
            "telegram" => Some(Self::Telegram),
            other => {
                if let Some(provider) = other.strip_prefix("oidc:") {
                    if !provider.is_empty() && other.len() <= 32 {
                        return Some(Self::Oidc(provider.to_owned()));
                    }
                }
                if let Some(rest) = other.strip_prefix("external:") {
                    if let Some((platform, site)) = rest.split_once(':') {
                        if !platform.is_empty() && !site.is_empty() && other.len() <= 32 {
                            return Some(Self::External {
                                platform: platform.to_owned(),
                                site: site.to_owned(),
                            });
                        }
                    }
                }
                None
            }
        }
    }
}

impl fmt::Display for IdentityType {
    fn fmt(&self, formatter: &mut fmt::Formatter<'_>) -> fmt::Result {
        formatter.write_str(&self.as_db_str())
    }
}

impl Serialize for IdentityType {
    fn serialize<S: serde::Serializer>(&self, serializer: S) -> Result<S::Ok, S::Error> {
        serializer.serialize_str(&self.as_db_str())
    }
}

impl<'de> Deserialize<'de> for IdentityType {
    fn deserialize<D: serde::Deserializer<'de>>(deserializer: D) -> Result<Self, D::Error> {
        let text = String::deserialize(deserializer)?;
        Self::parse(&text)
            .ok_or_else(|| serde::de::Error::custom(format!("invalid identity_type: {text}")))
    }
}

/// 识别标识状态枚举。
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum IdentityStatus {
    Active,
    Unbound,
    Erased,
}

impl IdentityStatus {
    pub const fn as_str(self) -> &'static str {
        match self {
            Self::Active => "active",
            Self::Unbound => "unbound",
            Self::Erased => "erased",
        }
    }

    pub fn parse(raw: &str) -> Option<Self> {
        match raw {
            "active" => Some(Self::Active),
            "unbound" => Some(Self::Unbound),
            "erased" => Some(Self::Erased),
            _ => None,
        }
    }
}

/// `<p>_user_identities` 持久化记录。
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct UserIdentity {
    pub id: i64,
    pub user_id: i64,
    pub scope_key: String,
    pub identity_type: IdentityType,
    pub identifier_key: Option<String>,
    pub identifier_raw: Option<String>,
    pub erased_hash: Option<String>,
    pub erased_lock_hash: Option<String>,
    pub is_primary: bool,
    pub verified_at: Option<UtcTimestamp>,
    pub verified_source: Option<String>,
    pub status: IdentityStatus,
    pub unbound_at: Option<UtcTimestamp>,
    pub active_slot_key: Option<String>,
    pub meta_json: Option<String>,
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

impl UserIdentity {
    /// 生成单绑生效槽位占位键 `<user_id>:<identity_type>`。
    pub fn make_active_slot_key(user_id: i64, identity_type: &IdentityType) -> String {
        format!("{user_id}:{}", identity_type.as_db_str())
    }

    /// 转换为零机密公开视图（对敏感标识支持脱敏展示）。
    pub fn to_view(&self, mask_sensitive: bool) -> UserIdentityView {
        let display = self.identifier_raw.as_deref().map(|raw| {
            if mask_sensitive {
                mask_identifier(&self.identity_type, raw)
            } else {
                raw.to_owned()
            }
        });
        UserIdentityView {
            id: self.id,
            user_id: self.user_id,
            scope_key: self.scope_key.clone(),
            identity_type: self.identity_type.clone(),
            identifier_display: display,
            is_primary: self.is_primary,
            verified: self.verified_at.is_some(),
            verified_at: self.verified_at,
            status: self.status,
            created_at: self.created_at,
        }
    }
}

/// 对外公开的身份绑定视图，不含任何哈希占位列、密码或机密。
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct UserIdentityView {
    #[serde(with = "snowflake_str")]
    pub id: i64,
    #[serde(with = "snowflake_str")]
    pub user_id: i64,
    pub scope_key: String,
    pub identity_type: IdentityType,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub identifier_display: Option<String>,
    pub is_primary: bool,
    pub verified: bool,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub verified_at: Option<UtcTimestamp>,
    pub status: IdentityStatus,
    pub created_at: UtcTimestamp,
}
