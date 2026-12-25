//! `<p>_user_sessions` 在线会话与设备令牌模型、一次性跨源换票与半认证挑战载荷。

use super::{User, opt_snowflake_str, snowflake_str};
use crate::identity::compat::UtcTimestamp;
use serde::{Deserialize, Serialize};
use std::fmt;

/// 会话类型枚举。
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum SessionKind {
    Web,
    AppDevice,
    Refresh,
}

impl SessionKind {
    pub const fn as_str(self) -> &'static str {
        match self {
            Self::Web => "web",
            Self::AppDevice => "app_device",
            Self::Refresh => "refresh",
        }
    }

    pub fn parse(raw: &str) -> Option<Self> {
        match raw {
            "web" => Some(Self::Web),
            "app_device" => Some(Self::AppDevice),
            "refresh" => Some(Self::Refresh),
            _ => None,
        }
    }
}

/// `<p>_user_sessions` 持久化记录；`Debug` 自动脱敏 `token_hash`。
#[derive(Clone, PartialEq, Eq)]
pub struct UserSession {
    pub id: i64,
    pub user_id: i64,
    pub realm_id: String,
    pub session_kind: SessionKind,
    pub token_hash: String,
    pub device_id: Option<String>,
    pub device_name: Option<String>,
    pub impersonator_user_id: Option<i64>,
    pub tenant_id: Option<String>,
    pub amr: Vec<String>,
    pub active_single_device_key: Option<String>,
    pub last_seen_ip: Option<String>,
    pub last_seen_at: UtcTimestamp,
    pub expires_at: UtcTimestamp,
    pub absolute_expires_at: UtcTimestamp,
    pub revoked_at: Option<UtcTimestamp>,
    pub revoked_reason: Option<String>,
    pub created_at: UtcTimestamp,
}

impl UserSession {
    /// 生成单设备互斥占位键 `<realm_id>:<session_kind>:<user_id>`。
    pub fn make_single_device_key(realm_id: &str, kind: SessionKind, user_id: i64) -> String {
        format!("{realm_id}:{}:{user_id}", kind.as_str())
    }

    /// 校验会话本身是否未吊销且在空闲期与绝对上限之内。
    pub fn is_valid_at(&self, now: UtcTimestamp) -> bool {
        self.revoked_at.is_none() && now < self.expires_at && now < self.absolute_expires_at
    }

    /// 转换为对外安全的活跃设备视图（不含 `token_hash`）。
    pub fn to_view(&self, current_session_id: Option<i64>) -> UserSessionView {
        UserSessionView {
            id: self.id,
            user_id: self.user_id,
            realm_id: self.realm_id.clone(),
            session_kind: self.session_kind,
            device_id: self.device_id.clone(),
            device_name: self.device_name.clone(),
            impersonator_user_id: self.impersonator_user_id,
            tenant_id: self.tenant_id.clone(),
            amr: self.amr.clone(),
            last_seen_ip: self.last_seen_ip.clone(),
            last_seen_at: self.last_seen_at,
            expires_at: self.expires_at,
            absolute_expires_at: self.absolute_expires_at,
            created_at: self.created_at,
            is_current: current_session_id == Some(self.id),
        }
    }
}

impl fmt::Debug for UserSession {
    fn fmt(&self, formatter: &mut fmt::Formatter<'_>) -> fmt::Result {
        formatter
            .debug_struct("UserSession")
            .field("id", &self.id)
            .field("user_id", &self.user_id)
            .field("realm_id", &self.realm_id)
            .field("session_kind", &self.session_kind)
            .field("token_hash", &"[REDACTED]")
            .field("device_id", &self.device_id)
            .field("impersonator_user_id", &self.impersonator_user_id)
            .field("expires_at", &self.expires_at)
            .field("absolute_expires_at", &self.absolute_expires_at)
            .field("revoked_at", &self.revoked_at)
            .finish()
    }
}

/// 单次 `JOIN` 鉴权热路径返回结果（同时取回会话、主体与可选模拟操作人状态）。
#[derive(Clone, Debug)]
pub struct SessionWithUser {
    pub session: UserSession,
    pub user: User,
    pub impersonator: Option<User>,
}

/// 对外公开的会话设备列表视图。
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct UserSessionView {
    #[serde(with = "snowflake_str")]
    pub id: i64,
    #[serde(with = "snowflake_str")]
    pub user_id: i64,
    pub realm_id: String,
    pub session_kind: SessionKind,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub device_id: Option<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub device_name: Option<String>,
    #[serde(
        default,
        skip_serializing_if = "Option::is_none",
        with = "opt_snowflake_str"
    )]
    pub impersonator_user_id: Option<i64>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub tenant_id: Option<String>,
    pub amr: Vec<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub last_seen_ip: Option<String>,
    pub last_seen_at: UtcTimestamp,
    pub expires_at: UtcTimestamp,
    pub absolute_expires_at: UtcTimestamp,
    pub created_at: UtcTimestamp,
    pub is_current: bool,
}

/// 通用半认证必做合规动作枚举（全部完成前不可进入受保护业务路由）。
#[derive(Clone, Debug, PartialEq, Eq, Hash, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum RequiredAction {
    VerifyTotp,
    EnrollTotp,
    RotatePassword,
    VerifyEmail,
    Custom(String),
}

impl RequiredAction {
    pub fn code(&self) -> String {
        match self {
            Self::VerifyTotp => "verify_totp".to_owned(),
            Self::EnrollTotp => "enroll_totp".to_owned(),
            Self::RotatePassword => "rotate_password".to_owned(),
            Self::VerifyEmail => "verify_email".to_owned(),
            Self::Custom(name) => name.clone(),
        }
    }
}

/// 半认证挑战令牌签名载荷（仅限访问 MFA 验证、强制改密与合规完成端点）。
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct ChallengeTokenPayload {
    pub user_id: i64,
    pub realm_id: String,
    pub security_stamp: String,
    pub session_kind: SessionKind,
    pub device_id: Option<String>,
    pub device_name: Option<String>,
    pub tenant_id: Option<String>,
    pub amr: Vec<String>,
    pub required_actions: Vec<RequiredAction>,
    pub issued_at_micros: i64,
}

/// 30 秒一次性跨源换票记录（供 iframe / WebView / 跨子域安全换取目标域会话）。
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct SessionTicket {
    pub ticket_hash: String,
    pub user_id: i64,
    pub realm_id: String,
    pub source_session_id: i64,
    pub audience: String,
    pub tenant_id: Option<String>,
    pub amr: Vec<String>,
    pub expires_at: UtcTimestamp,
    pub consumed: bool,
}
