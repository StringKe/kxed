//! 可选扩展表模型：认证安全流水、账号合并裁决、多租户与隐私数据导出快照。

use super::{
    opt_snowflake_str, snowflake_str, IdentityType, UserCredentialView, UserIdentityView,
    UserSessionView, UserView,
};
use crate::identity::compat::UtcTimestamp;
use serde::{Deserialize, Serialize};

/// `<p>_user_auth_events` 不可变认证安全流水记录（无 `updated_at` 与 `deleted_at`）。
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct AuthEventRecord {
    #[serde(with = "snowflake_str")]
    pub id: i64,
    pub realm_id: String,
    #[serde(
        default,
        skip_serializing_if = "Option::is_none",
        with = "opt_snowflake_str"
    )]
    pub user_id: Option<i64>,
    #[serde(
        default,
        skip_serializing_if = "Option::is_none",
        with = "opt_snowflake_str"
    )]
    pub session_id: Option<i64>,
    pub event_type: String,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub identity_type: Option<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub identifier_masked: Option<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub failure_reason: Option<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub client_ip: Option<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub user_agent: Option<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub device_fp: Option<String>,
    pub occurred_at: UtcTimestamp,
    pub created_at: UtcTimestamp,
}

/// `<p>_user_merges` 受控账号合并裁决记录（同一源主体至多被合并一次，严禁自合并与成环）。
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct UserMergeRecord {
    #[serde(with = "snowflake_str")]
    pub id: i64,
    pub realm_id: String,
    #[serde(with = "snowflake_str")]
    pub from_user_id: i64,
    #[serde(with = "snowflake_str")]
    pub to_user_id: i64,
    pub evidence_type: String,
    pub reason: String,
    pub merged_at: UtcTimestamp,
    pub created_by_id: Option<i64>,
    pub created_by_type: Option<String>,
}

/// 租户状态枚举。
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum TenantStatus {
    Active,
    Suspended,
}

impl TenantStatus {
    pub const fn as_str(self) -> &'static str {
        match self {
            Self::Active => "active",
            Self::Suspended => "suspended",
        }
    }

    pub fn parse(raw: &str) -> Option<Self> {
        match raw {
            "active" => Some(Self::Active),
            "suspended" => Some(Self::Suspended),
            _ => None,
        }
    }
}

/// `<p>_tenants` 多租户组织记录。
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct TenantRecord {
    pub id: String,
    pub realm_id: String,
    pub name: String,
    pub status: TenantStatus,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub status_reason: Option<String>,
    pub lock_version: i64,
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

/// 租户成员状态枚举。
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum MembershipStatus {
    Active,
    Removed,
}

impl MembershipStatus {
    pub const fn as_str(self) -> &'static str {
        match self {
            Self::Active => "active",
            Self::Removed => "removed",
        }
    }

    pub fn parse(raw: &str) -> Option<Self> {
        match raw {
            "active" => Some(Self::Active),
            "removed" => Some(Self::Removed),
            _ => None,
        }
    }
}

/// `<p>_memberships` 租户成员关系记录（经 `active_membership_key` 实现软删安全唯一锁）。
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct MembershipRecord {
    #[serde(with = "snowflake_str")]
    pub id: i64,
    pub tenant_id: String,
    #[serde(with = "snowflake_str")]
    pub user_id: i64,
    pub role: String,
    pub status: MembershipStatus,
    pub active_membership_key: Option<String>,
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

impl MembershipRecord {
    pub fn make_active_key(tenant_id: &str, user_id: i64) -> String {
        format!("{tenant_id}:{user_id}")
    }
}

/// 租户邀请状态枚举。
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum TenantInvitationStatus {
    Pending,
    Accepted,
    Revoked,
    Expired,
}

impl TenantInvitationStatus {
    pub const fn as_str(self) -> &'static str {
        match self {
            Self::Pending => "pending",
            Self::Accepted => "accepted",
            Self::Revoked => "revoked",
            Self::Expired => "expired",
        }
    }

    pub fn parse(raw: &str) -> Option<Self> {
        match raw {
            "pending" => Some(Self::Pending),
            "accepted" => Some(Self::Accepted),
            "revoked" => Some(Self::Revoked),
            "expired" => Some(Self::Expired),
            _ => None,
        }
    }
}

/// `<p>_tenant_invitations` 租户一次性高熵邀请令牌记录。
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct TenantInvitationRecord {
    pub id: i64,
    pub tenant_id: String,
    pub realm_id: String,
    pub identity_type: IdentityType,
    pub identifier_key: String,
    pub role: String,
    pub token_hash: String,
    pub status: TenantInvitationStatus,
    pub expires_at: UtcTimestamp,
    pub accepted_by_user_id: Option<i64>,
    pub accepted_at: Option<UtcTimestamp>,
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

/// GDPR / 应用商店隐私合规只读数据导出快照（绝不含任何凭据密文、哈希或令牌明文）。
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct UserPrivacySnapshot {
    pub exported_at: UtcTimestamp,
    pub user: UserView,
    pub identities: Vec<UserIdentityView>,
    pub credentials: Vec<UserCredentialView>,
    pub sessions: Vec<UserSessionView>,
    pub memberships: Vec<MembershipRecord>,
    pub recent_auth_events: Vec<AuthEventRecord>,
}
