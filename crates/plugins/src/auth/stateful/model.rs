use super::{AuthError, UnavailableCause};
use kxed_core::audit::{ActorIdKind, Stamp};
use kxed_core::{GuardName, Identity, IdentityError, SecretString};
use serde::{Deserialize, Serialize};
use std::{fmt, net::IpAddr};

/// 待签发或已持久化在认证记录中的账户主体标识、租户与安全戳。
#[derive(Clone, Serialize, Deserialize)]
pub struct AuthPrincipal {
    pub subject: String,
    pub tenant: Option<String>,
    pub security_stamp: Option<String>,
    /// 仅由 `AuthSessions::impersonate` 设置；`login` 与 `issue_token` 拒绝携带该字段的输入以防伪造模拟者。
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub(crate) impersonation: Option<Impersonation>,
}

/// 模拟会话记录的真实操作者及其搁置的原始会话记录 ID。
#[derive(Clone, Serialize, Deserialize)]
pub(crate) struct Impersonation {
    pub(crate) operator: Box<AuthPrincipal>,
    pub(crate) session: String,
}

impl AuthPrincipal {
    /// 以账户标识 `subject` 构造认证主体。
    pub fn new(subject: impl Into<String>) -> Self {
        Self {
            subject: subject.into(),
            tenant: None,
            security_stamp: None,
            impersonation: None,
        }
    }

    /// 模拟会话的真实操作者；普通登录为 `None`。
    pub fn impersonator(&self) -> Option<&AuthPrincipal> {
        self.impersonation
            .as_ref()
            .map(|impersonation| &*impersonation.operator)
    }

    pub fn with_tenant(mut self, tenant: impl Into<String>) -> Self {
        self.tenant = Some(tenant.into());
        self
    }

    pub fn with_security_stamp(mut self, stamp: impl Into<String>) -> Self {
        self.security_stamp = Some(stamp.into());
        self
    }

    /// subject 必须能转换成审计 actor id，否则这个用户做的写入无法记录创建者。
    pub(super) fn validate(&self, guard: &GuardName, kind: ActorIdKind) -> Result<(), AuthError> {
        kind.parse(&self.subject).map_err(|_| AuthError::Invalid)?;
        let identity = Identity::new(guard.clone(), self.subject.as_str(), "session")
            .map_err(|_| AuthError::Invalid)?;
        if let Some(tenant) = &self.tenant {
            identity
                .with_tenant(tenant.as_str())
                .map_err(|_| AuthError::Invalid)?;
        }
        if self
            .security_stamp
            .as_ref()
            .is_some_and(|stamp| stamp.is_empty() || stamp.len() > 256)
        {
            return Err(AuthError::Invalid);
        }
        match self.impersonator() {
            Some(operator)
                if operator.impersonation.is_some() || operator.subject == self.subject =>
            {
                Err(AuthError::Invalid)
            }
            Some(operator) => operator.validate(guard, kind),
            None => Ok(()),
        }
    }
}

impl fmt::Debug for AuthPrincipal {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.debug_struct("AuthPrincipal")
            .field("subject", &self.subject)
            .field("tenant", &self.tenant)
            .field(
                "security_stamp",
                &self.security_stamp.as_ref().map(|_| "[REDACTED]"),
            )
            .field("impersonator", &self.impersonator())
            .finish()
    }
}

/// 有状态认证记录的凭据形态。
#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum AuthKind {
    Token,
    Session,
}

impl AuthKind {
    pub fn scheme(self) -> &'static str {
        match self {
            Self::Token => "token",
            Self::Session => Identity::SESSION_SCHEME,
        }
    }
}

/// 签发新认证记录时对同一主体存量活跃记录的处理策略。
#[derive(Clone, Copy, Debug, Default)]
pub enum LoginPolicy {
    /// 保留存量活跃记录，超出 `max_sessions_per_subject` 时拒绝签发。
    #[default]
    Concurrent,
    /// 替换同一 `device` 标签下的存量活跃记录。
    ReplaceDevice,
    /// 替换该主体的全部存量活跃记录。
    ReplaceAll,
}

/// 单次会话登录或令牌签发的可选参数。
#[derive(Clone, Debug)]
pub struct LoginOptions {
    pub device: String,
    /// 令牌允许的权限模式列表；默认 `["*"]` 继承账户完整角色与权限，传空列表则不授予任何权限。
    pub abilities: Vec<String>,
    pub lifetime_secs: Option<u64>,
    pub idle_secs: Option<u64>,
    pub policy: LoginPolicy,
    /// Cookie 登录的「记住我」开关：有效期取 `remember_lifetime` 且不设闲置超时；令牌签发不接受该选项。
    pub remember: bool,
    /// 发起登录的客户端 IP（如 `ctx.client_ip()`）；默认不记录。
    pub ip: Option<IpAddr>,
    /// 登录请求的 `User-Agent`（剥离控制字符并按 256 字节字符边界截断）；默认不记录。
    pub user_agent: Option<String>,
}

impl Default for LoginOptions {
    fn default() -> Self {
        Self {
            device: String::new(),
            abilities: vec!["*".to_owned()],
            lifetime_secs: None,
            idle_secs: None,
            policy: LoginPolicy::default(),
            remember: false,
            ip: None,
            user_agent: None,
        }
    }
}

/// `AuthSessionInfo::user_agent` 的字节上限。
pub(crate) const MAX_USER_AGENT_BYTES: usize = 256;

pub(super) fn bounded_user_agent(raw: &str) -> Option<String> {
    let mut text: String = raw.chars().filter(|c| !c.is_control()).collect();
    let end = kxed_utils::text::truncate_bytes(&text, MAX_USER_AGENT_BYTES).len();
    text.truncate(end);
    (!text.is_empty()).then_some(text)
}

/// 对外展示与查询的认证会话或令牌元数据摘要（不含令牌哈希与安全戳）。
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct AuthSessionInfo {
    pub id: String,
    pub guard: GuardName,
    pub subject: String,
    pub tenant: Option<String>,
    pub kind: AuthKind,
    pub device: String,
    pub abilities: Vec<String>,
    pub created_at: i64,
    pub expires_at: i64,
    pub last_seen_at: i64,
    pub idle_secs: u64,
    /// 是否为「记住我」Cookie 登录；共享 Cookie 的持久到期时间取其上勾选该标记的最晚记录。
    #[serde(default)]
    pub remember: bool,
    /// 模拟登录期间真实操作者的账户标识。
    #[serde(default)]
    pub impersonator: Option<String>,
    /// 登录时的客户端 IP 地址（敏感个人信息，仅向本人与管理员展示）。
    #[serde(default)]
    pub ip: Option<IpAddr>,
    /// 登录时的 `User-Agent`（至多 256 字节，展示范围同 `ip`）。
    #[serde(default)]
    pub user_agent: Option<String>,
}

/// 认证存储持久化的完整记录载荷。
#[derive(Clone, Serialize, Deserialize)]
pub struct StoredAuthSession {
    pub info: AuthSessionInfo,
    pub principal: AuthPrincipal,
    pub token_hash: Option<String>,
    /// Cookie 登录绑定的 `SessionKey` 摘要（不保存原始 Cookie 值）。
    pub cookie_id: Option<String>,
}

impl StoredAuthSession {
    /// 解码存储记录体并校验长度与字段一致性；报错仅返回损坏类别而不回显记录体。
    #[cfg(any(
        any(feature = "auth-sql", all(feature = "auth", feature = "seaorm")),
        feature = "auth-redis",
        feature = "fuzz"
    ))]
    pub(crate) fn decode_body(body: &str, id: &str) -> Result<Self, AuthError> {
        let corrupt =
            |reason: &str| AuthError::unavailable_detailed(UnavailableCause::StoreCorrupt, reason);
        if body.len() > 32_768 {
            return Err(corrupt("body exceeds 32768 bytes"));
        }
        let record: Self =
            serde_json::from_str(body).map_err(|_| corrupt("body is not a session record"))?;
        if record.info.id != id
            || record.info.subject != record.principal.subject
            || record.info.tenant != record.principal.tenant
        {
            return Err(corrupt("body does not match its row"));
        }
        Ok(record)
    }

    pub fn is_active(&self, now: i64) -> bool {
        self.info.expires_at > now
            && (self.info.idle_secs == 0
                || self
                    .info
                    .last_seen_at
                    .saturating_add(self.info.idle_secs as i64)
                    > now)
    }

    /// 签发时已校验过主体，存储里的记录无法组成身份只能是记录损坏。
    pub fn identity(&self) -> Result<Identity, AuthError> {
        let corrupt = |error: IdentityError| {
            AuthError::unavailable_detailed(UnavailableCause::StoreCorrupt, error)
        };
        let mut identity = Identity::new(
            self.info.guard.clone(),
            self.principal.subject.as_str(),
            self.info.kind.scheme(),
        )
        .map_err(corrupt)?;
        if let Some(tenant) = &self.principal.tenant {
            identity = identity.with_tenant(tenant.as_str()).map_err(corrupt)?;
        }
        if let Some(operator) = self.principal.impersonator() {
            let mut real = Identity::new(
                self.info.guard.clone(),
                operator.subject.as_str(),
                self.info.kind.scheme(),
            )
            .map_err(corrupt)?;
            if let Some(tenant) = &operator.tenant {
                real = real.with_tenant(tenant.as_str()).map_err(corrupt)?;
            }
            identity = identity.with_impersonator(real).map_err(corrupt)?;
        }
        let restricted = self.info.kind == AuthKind::Token
            && !self.info.abilities.iter().any(|ability| ability == "*");
        if restricted {
            identity = identity
                .with_abilities(self.info.abilities.iter().map(String::as_str))
                .map_err(corrupt)?;
        }
        if let Ok(expires_at) = u64::try_from(self.info.expires_at) {
            identity = identity.with_expires_at(
                std::time::UNIX_EPOCH + std::time::Duration::from_secs(expires_at),
            );
        }
        identity
            .with_auth_session(self.info.id.as_str())
            .map_err(corrupt)
    }
}

/// 存储写入与撤销携带的审计上下文；`retention_secs` 为 0 时撤销直接物理删除记录。
#[derive(Clone, Debug)]
pub struct AuthAudit {
    pub now: i64,
    pub by: Stamp,
    pub retention_secs: u64,
}

/// [`crate::auth::AuthSessions::issue_token`] 签发的有状态令牌明文及其记录摘要。
pub struct IssuedToken {
    pub token: SecretString,
    pub session: AuthSessionInfo,
}

/// 按主体撤销认证记录的作用范围。
#[derive(Clone, Debug)]
pub enum RevokeScope {
    /// 撤销该主体的全部记录并关闭关联长连接。
    All,
    /// 仅撤销指定记录 ID。
    Session(String),
    /// 仅撤销指定设备名称的记录。
    Device(String),
    /// 撤销除指定记录 ID 以外的全部记录。
    Except(String),
}

impl RevokeScope {
    pub fn matches(&self, info: &AuthSessionInfo) -> bool {
        match self {
            Self::All => true,
            Self::Session(id) => info.id == *id,
            Self::Device(device) => info.device == *device,
            Self::Except(id) => info.id != *id,
        }
    }
}
