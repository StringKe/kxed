//! `<p>_users` 极窄主体核心表模型与零机密公开视图。

use super::{opt_snowflake_str, snowflake_str};
use crate::identity::compat::UtcTimestamp;
use serde::{Deserialize, Serialize};
use std::fmt;

/// 主体类型枚举（小写 `snake_case` 单一真源）。
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum UserKind {
    Guest,
    Member,
    Staff,
    Service,
}

impl UserKind {
    pub const fn as_str(self) -> &'static str {
        match self {
            Self::Guest => "guest",
            Self::Member => "member",
            Self::Staff => "staff",
            Self::Service => "service",
        }
    }

    pub fn parse(raw: &str) -> Option<Self> {
        match raw {
            "guest" => Some(Self::Guest),
            "member" => Some(Self::Member),
            "staff" => Some(Self::Staff),
            "service" => Some(Self::Service),
            _ => None,
        }
    }
}

/// 主体生命周期状态（除 `Active` 外全部立即阻断登录、会话续期与 API Key 校验）。
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum UserStatus {
    Active,
    Suspended,
    Banned,
    Erased,
    Deleted,
    Merged,
}

impl UserStatus {
    pub const fn as_str(self) -> &'static str {
        match self {
            Self::Active => "active",
            Self::Suspended => "suspended",
            Self::Banned => "banned",
            Self::Erased => "erased",
            Self::Deleted => "deleted",
            Self::Merged => "merged",
        }
    }

    pub fn parse(raw: &str) -> Option<Self> {
        match raw {
            "active" => Some(Self::Active),
            "suspended" => Some(Self::Suspended),
            "banned" => Some(Self::Banned),
            "erased" => Some(Self::Erased),
            "deleted" => Some(Self::Deleted),
            "merged" => Some(Self::Merged),
            _ => None,
        }
    }

    pub const fn is_active(self) -> bool {
        matches!(self, Self::Active)
    }
}

/// `<p>_users` 持久化记录；`Debug` 自动脱敏 `security_stamp`。
#[derive(Clone, PartialEq, Eq)]
pub struct User {
    pub id: i64,
    pub realm_id: String,
    pub public_id: String,
    pub kind: UserKind,
    pub status: UserStatus,
    pub status_reason: Option<String>,
    pub merged_into_user_id: Option<i64>,
    pub security_stamp: String,
    pub revoked_before_at: Option<UtcTimestamp>,
    pub preferred_locale: Option<String>,
    pub timezone: Option<String>,
    pub erased_at: Option<UtcTimestamp>,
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

impl User {
    /// 四项主体活性校验：未软删且 `status == Active`。
    pub fn is_operable(&self) -> bool {
        self.deleted_at.is_none() && self.status == UserStatus::Active
    }

    /// 转换为零机密公开视图（不含 `security_stamp`，63 位 ID 序列化为字符串）。
    pub fn to_view(&self) -> UserView {
        UserView {
            id: self.id,
            realm_id: self.realm_id.clone(),
            public_id: self.public_id.clone(),
            kind: self.kind,
            status: self.status,
            status_reason: self.status_reason.clone(),
            merged_into_user_id: self.merged_into_user_id,
            preferred_locale: self.preferred_locale.clone(),
            timezone: self.timezone.clone(),
            erased_at: self.erased_at,
            created_at: self.created_at,
            updated_at: self.updated_at,
        }
    }
}

impl fmt::Debug for User {
    fn fmt(&self, formatter: &mut fmt::Formatter<'_>) -> fmt::Result {
        formatter
            .debug_struct("User")
            .field("id", &self.id)
            .field("realm_id", &self.realm_id)
            .field("public_id", &self.public_id)
            .field("kind", &self.kind)
            .field("status", &self.status)
            .field("security_stamp", &"[REDACTED]")
            .field("deleted_at", &self.deleted_at)
            .finish()
    }
}

/// 对外安全展示的主体视图，63 位雪花 ID 一律序列化为字符串，零机密字段。
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct UserView {
    #[serde(with = "snowflake_str")]
    pub id: i64,
    pub realm_id: String,
    pub public_id: String,
    pub kind: UserKind,
    pub status: UserStatus,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub status_reason: Option<String>,
    #[serde(
        default,
        skip_serializing_if = "Option::is_none",
        with = "opt_snowflake_str"
    )]
    pub merged_into_user_id: Option<i64>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub preferred_locale: Option<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub timezone: Option<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub erased_at: Option<UtcTimestamp>,
    pub created_at: UtcTimestamp,
    pub updated_at: UtcTimestamp,
}
