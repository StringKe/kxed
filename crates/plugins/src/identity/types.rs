//! 服务层与路由层共享的请求/响应领域类型（不含机密明文的 `Debug` 输出，支持外部事务 `PendingEvents`）。

use crate::identity::compat::{AuditActorStamp, UtcTimestamp};
use crate::identity::config::DeleteMode;
use crate::identity::events::PendingEvents;
use crate::identity::hooks::RiskCtx;
use crate::identity::model::{
    IdentityType, RequiredAction, SessionKind, User, UserCredential, UserIdentity, UserKind,
    UserSession,
};
use kxed_core::SecretString;
use serde::{Deserialize, Serialize};
use std::fmt;
use std::time::Duration;

/// 注册新主体请求参数。
#[derive(Clone)]
pub struct RegisterRequest {
    pub realm_id: String,
    pub kind: UserKind,
    pub identity_type: IdentityType,
    pub identifier: String,
    pub scope_override: Option<String>,
    pub password: Option<SecretString>,
    pub display_name: Option<String>,
    pub preferred_locale: Option<String>,
    pub timezone: Option<String>,
    pub verified: bool,
    pub verified_source: Option<String>,
    pub is_must_rotate_password: bool,
    pub risk: RiskCtx,
    pub actor: AuditActorStamp,
}

impl fmt::Debug for RegisterRequest {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.debug_struct("RegisterRequest")
            .field("realm_id", &self.realm_id)
            .field("kind", &self.kind)
            .field("identity_type", &self.identity_type)
            .field("has_password", &self.password.is_some())
            .finish()
    }
}

/// 登录或注册签发会话时的设备与上下文选项。
#[derive(Clone, Debug, Default)]
pub struct IssueSessionOptions {
    pub session_kind: Option<SessionKind>,
    pub device_id: Option<String>,
    pub device_name: Option<String>,
    pub tenant_id: Option<String>,
    pub client_ip: Option<String>,
    pub user_agent: Option<String>,
    pub amr: Vec<String>,
    pub impersonator_user_id: Option<i64>,
}

/// 签发会话结果（`raw_token` 仅此一次返回明文，落库仅存 `token_hash`）。
#[derive(Clone)]
pub struct IssuedSession {
    pub raw_token: SecretString,
    pub session: UserSession,
    pub user: User,
}

impl fmt::Debug for IssuedSession {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.debug_struct("IssuedSession")
            .field("session_id", &self.session.id)
            .field("user_id", &self.user.id)
            .field("raw_token", &"[REDACTED]")
            .finish()
    }
}

/// 登录流程结果：直接签发正式会话，或返回受限半认证挑战（MFA / 强制改密 / 自定义合规项）。
#[derive(Clone, Debug)]
#[allow(clippy::large_enum_variant)]
pub enum LoginOutcome {
    Authenticated(IssuedSession),
    Challenge {
        challenge_token: String,
        user_id: i64,
        required_actions: Vec<RequiredAction>,
    },
}

/// 密码登录请求参数。
#[derive(Clone)]
pub struct PasswordLoginRequest {
    pub realm_id: String,
    pub identity_type: IdentityType,
    pub identifier: String,
    pub scope_override: Option<String>,
    pub password: SecretString,
    pub session: IssueSessionOptions,
    pub risk: RiskCtx,
}

impl fmt::Debug for PasswordLoginRequest {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.debug_struct("PasswordLoginRequest")
            .field("realm_id", &self.realm_id)
            .field("identity_type", &self.identity_type)
            .field("password", &"[REDACTED]")
            .finish()
    }
}

/// 单输入框自动识别标识类型的密码登录请求（按 Realm 策略已启用标识顺序解析，恒定防枚举）。
#[derive(Clone)]
pub struct AutoPasswordLoginRequest {
    pub realm_id: String,
    pub identifier: String,
    pub scope_override: Option<String>,
    pub password: SecretString,
    pub session: IssueSessionOptions,
    pub risk: RiskCtx,
}

impl fmt::Debug for AutoPasswordLoginRequest {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.debug_struct("AutoPasswordLoginRequest")
            .field("realm_id", &self.realm_id)
            .field("password", &"[REDACTED]")
            .finish()
    }
}

/// 绑定新身份请求参数。
#[derive(Clone, Debug)]
pub struct BindIdentityRequest {
    pub user_id: i64,
    pub identity_type: IdentityType,
    pub identifier: String,
    pub scope_override: Option<String>,
    pub verified: bool,
    pub verified_source: Option<String>,
    pub set_primary: bool,
    pub actor: AuditActorStamp,
}

/// 换绑身份请求参数（同类型旧标识置 `unbound` 释放槽位并写入/恢复新标识）。
#[derive(Clone, Debug)]
pub struct RebindIdentityRequest {
    pub user_id: i64,
    pub identity_type: IdentityType,
    pub new_identifier: String,
    pub scope_override: Option<String>,
    pub verified_source: Option<String>,
    pub actor: AuditActorStamp,
}

/// 删除 / 注销账号请求参数。
#[derive(Clone, Debug)]
pub struct DeleteAccountRequest {
    pub user_id: i64,
    pub mode: Option<DeleteMode>,
    pub reason: String,
    pub actor: AuditActorStamp,
}

/// 满冷静期恢复原账号请求参数。
#[derive(Clone, Debug)]
pub struct ReopenAccountRequest {
    pub realm_id: String,
    pub identity_type: IdentityType,
    pub identifier: String,
    pub scope_override: Option<String>,
    pub verified_source: String,
    pub actor: AuditActorStamp,
}

/// 签发 PAT / API Key 请求参数（`ttl` 强制受 `max_ttl_days <= 90` 约束）。
#[derive(Clone, Debug)]
pub struct IssueApiKeyRequest {
    pub user_id: i64,
    pub label: String,
    pub abilities: Vec<String>,
    pub tenant_id: Option<String>,
    pub ttl: Duration,
    pub allowed_cidrs: Vec<String>,
    pub rate_limit_per_min: Option<u32>,
    pub on_behalf_of_allowed: bool,
    pub actor: AuditActorStamp,
}

/// 签发 PAT / API Key 结果（`raw_token` 仅此一次返回明文）。
#[derive(Clone)]
pub struct IssuedApiKey {
    pub raw_token: SecretString,
    pub credential: UserCredential,
}

impl fmt::Debug for IssuedApiKey {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.debug_struct("IssuedApiKey")
            .field("credential_id", &self.credential.id)
            .field("key_prefix", &self.credential.key_prefix)
            .field("raw_token", &"[REDACTED]")
            .finish()
    }
}

/// 验证 PAT / API Key 通过后的主体与能力快照。
#[derive(Clone, Debug)]
pub struct VerifiedApiKey {
    pub user: User,
    pub credential: UserCredential,
    pub abilities: Vec<String>,
    pub tenant_id: Option<String>,
    pub on_behalf_of_allowed: bool,
}

/// 发起 TOTP 绑定结果（`secret_base32` 与 `recovery_codes` 仅此一次返回明文）。
#[derive(Clone)]
pub struct TotpEnrollmentOutput {
    pub credential_id: i64,
    pub secret_base32: SecretString,
    pub otpauth_uri: String,
    pub recovery_codes: Vec<String>,
    pub expires_at: UtcTimestamp,
}

impl fmt::Debug for TotpEnrollmentOutput {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.debug_struct("TotpEnrollmentOutput")
            .field("credential_id", &self.credential_id)
            .field("secret_base32", &"[REDACTED]")
            .field("recovery_code_count", &self.recovery_codes.len())
            .finish()
    }
}

/// 密钥轮换重加密统计报告（用于 `./app identity rekey-secrets` 与 Fly `rekey_totp`）。
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
pub struct RekeyReport {
    pub rekeyed: u64,
    pub skipped: u64,
    pub unreadable: u64,
}

/// 批量导入用户请求（适配 HR 同步与 CLI `import-user`，支持幂等与 `is_must_rotate`）。
#[derive(Clone)]
pub struct ImportUserRequest {
    pub realm_id: String,
    pub kind: UserKind,
    pub public_id: Option<String>,
    pub identities: Vec<(IdentityType, String, bool)>,
    pub initial_password: Option<SecretString>,
    pub is_must_rotate: bool,
    pub display_name: Option<String>,
    pub preferred_locale: Option<String>,
    pub timezone: Option<String>,
    pub actor: AuditActorStamp,
}

impl fmt::Debug for ImportUserRequest {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.debug_struct("ImportUserRequest")
            .field("realm_id", &self.realm_id)
            .field("kind", &self.kind)
            .field("identity_count", &self.identities.len())
            .field("has_password", &self.initial_password.is_some())
            .finish()
    }
}

/// 外部事务写操作的标准返回包装：携带输出与待提交后派发的 `PendingEvents`。
#[derive(Clone, Debug)]
pub struct TxOutput<T> {
    pub value: T,
    pub pending_events: PendingEvents,
}

impl<T> TxOutput<T> {
    pub fn new(value: T, pending_events: PendingEvents) -> Self {
        Self {
            value,
            pending_events,
        }
    }
}

/// 账号完整只读概况（供账户中心与 Fly `AccountService::profile` 共用）。
#[derive(Clone, Debug)]
pub struct UserAccountSummary {
    pub user: User,
    pub identities: Vec<UserIdentity>,
    pub has_password: bool,
    pub is_must_rotate_password: bool,
    pub totp_enabled: bool,
    pub passkey_count: usize,
    pub withdrawal_pin_enabled: bool,
}
