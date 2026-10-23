use super::{AuthError, UnavailableCause};
use kxed_core::audit::{ActorIdKind, Stamp};
use kxed_core::{GuardName, Identity, IdentityError, SecretString};
use serde::{Deserialize, Serialize};
use std::{fmt, future::Future, net::IpAddr, pin::Pin};

#[derive(Clone, Serialize, Deserialize)]
pub struct AuthPrincipal {
    pub subject: String,
    pub tenant: Option<String>,
    pub security_stamp: Option<String>,
    /// 只由 `AuthSessions::impersonate` 写入，`login` 与 `issue_token` 拒绝带它的 principal，应用伪造不出模拟者。
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub(crate) impersonation: Option<Impersonation>,
}

/// 模拟会话记下的真实操作者与他被搁置的那条认证记录：撤销操作者让这条记录消失，模拟会话随之失效；
/// 退出模拟把它原样绑回 cookie，期限、「记住我」与 abilities 都不变。
#[derive(Clone, Serialize, Deserialize)]
pub(crate) struct Impersonation {
    pub(crate) operator: Box<AuthPrincipal>,
    pub(crate) session: String,
}

impl AuthPrincipal {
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
            Self::Session => "session",
        }
    }
}

#[derive(Clone, Copy, Debug, Default)]
pub enum LoginPolicy {
    #[default]
    Concurrent,
    ReplaceDevice,
    ReplaceAll,
}

#[derive(Clone, Debug)]
pub struct LoginOptions {
    pub device: String,
    /// 缺省 `["*"]`，token 带账户的全部角色与权限；要收窄时列出可用的权限，写空表则什么都不放行。
    pub abilities: Vec<String>,
    pub lifetime_secs: Option<u64>,
    pub idle_secs: Option<u64>,
    pub policy: LoginPolicy,
    /// cookie 登录的「记住我」：期限取 `remember_lifetime`、不闲置过期，session cookie 跨浏览器重启保留；token 签发不接受。
    pub remember: bool,
    /// 发起登录的客户端地址，传 `ctx.client_ip()`（与 `ClientIp` 同一结论，已按 `security.trusted_proxy` 还原）；缺省不记。
    pub ip: Option<IpAddr>,
    /// 登录请求的 `User-Agent`，去掉控制字符后按 256 字节在字符边界截断；缺省不记。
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
    let mut end = text.len().min(MAX_USER_AGENT_BYTES);
    while !text.is_char_boundary(end) {
        end -= 1;
    }
    text.truncate(end);
    (!text.is_empty()).then_some(text)
}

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
    /// 「记住我」的 cookie 登录；cookie 的持久期限按 session 上带这个标记的记录推出，旧记录读回为 false。
    #[serde(default)]
    pub remember: bool,
    /// 模拟登录时真实操作者的账户 id，`sessions(subject)` 列出时看得出哪些会话是别人以这个账户身份登入的。
    #[serde(default)]
    pub impersonator: Option<String>,
    /// 登录时的客户端地址；签发时没有传或升级前签发的记录为 `None`。这是个人信息，只展示给账户本人与运维。
    #[serde(default)]
    pub ip: Option<IpAddr>,
    /// 登录时的 `User-Agent`，至多 256 字节；展示范围同 `ip`。
    #[serde(default)]
    pub user_agent: Option<String>,
}

#[derive(Clone, Serialize, Deserialize)]
pub struct StoredAuthSession {
    pub info: AuthSessionInfo,
    pub principal: AuthPrincipal,
    pub token_hash: Option<String>,
    /// cookie 登录绑定的 session，存 `SessionKey` 摘要而不是 cookie 原值，与 `token_hash` 同一口径。
    pub cookie_id: Option<String>,
}

impl StoredAuthSession {
    /// SQL 存储 `body` 列的解码：超过 32768 字节、不是会话记录、与所在行的 id 或 principal 不符都是记录损坏。
    /// 记录体里有 token 摘要与主体信息，报错只写损坏的类别，不输出内容。
    #[cfg(any(feature = "storage-sql", feature = "fuzz"))]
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
        identity
            .with_auth_session(self.info.id.as_str())
            .map_err(corrupt)
    }
}

/// 一次写入的时刻、操作者与撤销后的保留期；`retention_secs` 为 0 时撤销直接删除记录。
#[derive(Clone, Debug)]
pub struct AuthAudit {
    pub now: i64,
    pub by: Stamp,
    pub retention_secs: u64,
}

pub struct IssuedToken {
    pub token: SecretString,
    pub session: AuthSessionInfo,
}

#[derive(Clone, Debug)]
pub enum RevokeScope {
    All,
    Session(String),
    Device(String),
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

/// 应用的账户检查，实现时直接写 `async fn is_valid`；`Arc<V>` 同样可以传给 `with_store`。
pub trait AuthSessionValidator: Send + Sync + 'static {
    fn is_valid(
        &self,
        session: &StoredAuthSession,
    ) -> impl Future<Output = Result<bool, AuthError>> + Send;
}

impl<V: AuthSessionValidator> AuthSessionValidator for std::sync::Arc<V> {
    fn is_valid(
        &self,
        session: &StoredAuthSession,
    ) -> impl Future<Output = Result<bool, AuthError>> + Send {
        AuthSessionValidator::is_valid(&**self, session)
    }
}

/// `async fn` 的 trait 不能做成 trait object，guard 内部经这一层装箱后统一存放。
pub(crate) trait ErasedValidator: Send + Sync + 'static {
    fn is_valid<'a>(&'a self, session: &'a StoredAuthSession) -> ValidFuture<'a>;
}

type ValidFuture<'a> = Pin<Box<dyn Future<Output = Result<bool, AuthError>> + Send + 'a>>;

impl<V: AuthSessionValidator> ErasedValidator for V {
    fn is_valid<'a>(&'a self, session: &'a StoredAuthSession) -> ValidFuture<'a> {
        Box::pin(AuthSessionValidator::is_valid(self, session))
    }
}

pub(crate) type SharedValidator = std::sync::Arc<dyn ErasedValidator>;

pub(crate) fn share(validator: impl AuthSessionValidator) -> SharedValidator {
    std::sync::Arc::new(validator)
}
