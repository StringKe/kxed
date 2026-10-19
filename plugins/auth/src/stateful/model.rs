use super::UnavailableCause;
use kxed_core::audit::{ActorIdKind, Stamp};
use kxed_core::{GuardName, Identity, IdentityError, SecretString};
use serde::{Deserialize, Serialize};
use std::{fmt, future::Future, pin::Pin};

#[non_exhaustive]
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum AuthError {
    Invalid,
    Unauthorized,
    Capacity,
    Unavailable,
}

impl fmt::Display for AuthError {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str(match self {
            Self::Invalid => "invalid authentication input",
            Self::Unauthorized => "authentication is no longer valid",
            Self::Capacity => "authentication session capacity exceeded",
            Self::Unavailable => "authentication storage or validator is unavailable",
        })
    }
}

impl std::error::Error for AuthError {}

/// 存储不可用时重发至多多签一个会话，归 `NotExecuted`；容量用尽要等会话过期或撤销，原样重发得到同样结果。
impl kxed_core::CallFailure for AuthError {
    fn code(&self) -> &'static str {
        match self {
            Self::Invalid => "auth_invalid_request",
            Self::Unauthorized => "unauthorized",
            Self::Capacity => "auth_capacity_exceeded",
            Self::Unavailable => "auth_unavailable",
        }
    }

    fn class(&self) -> kxed_core::FailureClass {
        match self {
            Self::Unavailable => kxed_core::FailureClass::NotExecuted,
            Self::Invalid | Self::Unauthorized | Self::Capacity => kxed_core::FailureClass::Settled,
        }
    }
}

impl From<AuthError> for kxed_core::AppErr {
    fn from(error: AuthError) -> Self {
        use kxed_core::StatusCode;
        let status = match error {
            AuthError::Invalid => StatusCode::BAD_REQUEST,
            AuthError::Unauthorized => StatusCode::UNAUTHORIZED,
            AuthError::Capacity => StatusCode::TOO_MANY_REQUESTS,
            AuthError::Unavailable => StatusCode::SERVICE_UNAVAILABLE,
        };
        kxed_core::call_failure_error_of(&error, status)
    }
}

#[derive(Clone, Serialize, Deserialize)]
pub struct AuthPrincipal {
    pub subject: String,
    pub tenant: Option<String>,
    pub security_stamp: Option<String>,
}

impl AuthPrincipal {
    pub fn new(subject: impl Into<String>) -> Self {
        Self {
            subject: subject.into(),
            tenant: None,
            security_stamp: None,
        }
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
        Ok(())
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
    pub lifetime_seconds: Option<u64>,
    pub idle_seconds: Option<u64>,
    pub policy: LoginPolicy,
    /// cookie 登录的「记住我」：期限取 `remember_lifetime`、不闲置过期，session cookie 跨浏览器重启保留；token 签发不接受。
    pub remember: bool,
}

impl Default for LoginOptions {
    fn default() -> Self {
        Self {
            device: String::new(),
            abilities: vec!["*".to_owned()],
            lifetime_seconds: None,
            idle_seconds: None,
            policy: LoginPolicy::default(),
            remember: false,
        }
    }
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
    pub idle_seconds: u64,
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
    pub fn is_active(&self, now: i64) -> bool {
        self.info.expires_at > now
            && (self.info.idle_seconds == 0
                || self
                    .info
                    .last_seen_at
                    .saturating_add(self.info.idle_seconds as i64)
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
        identity
            .with_auth_session(self.info.id.as_str())
            .map_err(corrupt)
    }
}

/// 一次写入的时刻、操作者与撤销后的保留期；`retention_seconds` 为 0 时撤销直接删除记录。
#[derive(Clone, Debug)]
pub struct AuthAudit {
    pub now: i64,
    pub by: Stamp,
    pub retention_seconds: u64,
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

#[cfg(test)]
mod error_tests {
    use super::AuthError;
    use crate::PasswordVerifyError;
    use kxed_core::{AppErr, CallFailure, FailureClass, StatusCode};

    #[test]
    fn auth_errors_map_by_their_failure_class() {
        let cases = [
            (
                AuthError::Invalid,
                StatusCode::BAD_REQUEST,
                "auth_invalid_request",
            ),
            (
                AuthError::Unauthorized,
                StatusCode::UNAUTHORIZED,
                "unauthorized",
            ),
            (
                AuthError::Capacity,
                StatusCode::TOO_MANY_REQUESTS,
                "auth_capacity_exceeded",
            ),
            (
                AuthError::Unavailable,
                StatusCode::SERVICE_UNAVAILABLE,
                "auth_unavailable",
            ),
        ];
        for (error, status, code) in cases {
            assert!(!error.may_have_executed(), "{error:?}");
            let retried = error.class() == FailureClass::NotExecuted;
            assert_eq!(retried, error == AuthError::Unavailable);
            let response = AppErr::from(error);
            assert_eq!((response.status(), response.code()), (status, Some(code)));
        }
    }

    #[test]
    fn password_errors_hide_the_stored_hash_problem() {
        let rejected = AppErr::from(PasswordVerifyError::HashRejected);
        assert_eq!(rejected.status(), StatusCode::INTERNAL_SERVER_ERROR);
        assert_eq!(rejected.code(), Some("password_hash_rejected"));
        assert_eq!(rejected.to_string(), "internal error");
        let long = AppErr::from(PasswordVerifyError::InputTooLong);
        assert_eq!(
            (long.status(), long.code()),
            (StatusCode::BAD_REQUEST, Some("password_too_long"))
        );
        for busy in [PasswordVerifyError::Busy, PasswordVerifyError::Unavailable] {
            assert_eq!(busy.class(), FailureClass::NotExecuted, "{busy:?}");
            assert_eq!(AppErr::from(busy).status(), StatusCode::SERVICE_UNAVAILABLE);
        }
    }
}
