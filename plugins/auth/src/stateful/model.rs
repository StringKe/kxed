use kxed_core::{Identity, SecretString};
use serde::{Deserialize, Serialize};
use std::{fmt, future::Future, pin::Pin};

pub type AuthFuture<'a, T> = Pin<Box<dyn Future<Output = Result<T, AuthError>> + Send + 'a>>;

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

    pub(super) fn validate(&self) -> Result<(), AuthError> {
        let identity = Identity::new(crate::auth_guard(), self.subject.as_str(), "session")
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

#[derive(Clone, Debug, Default)]
pub struct LoginOptions {
    pub device: String,
    pub abilities: Vec<String>,
    pub lifetime_seconds: Option<u64>,
    pub idle_seconds: Option<u64>,
    pub policy: LoginPolicy,
}

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct AuthSessionInfo {
    pub id: String,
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
    pub cookie_id: Option<String>,
}

impl StoredAuthSession {
    pub fn active(&self, now: i64) -> bool {
        self.info.expires_at > now
            && (self.info.idle_seconds == 0
                || self
                    .info
                    .last_seen_at
                    .saturating_add(self.info.idle_seconds as i64)
                    > now)
    }

    pub fn identity(&self) -> Result<Identity, AuthError> {
        let mut identity = Identity::new(
            crate::auth_guard(),
            self.principal.subject.as_str(),
            self.info.kind.scheme(),
        )
        .map_err(|_| AuthError::Unavailable)?;
        if let Some(tenant) = &self.principal.tenant {
            identity = identity
                .with_tenant(tenant.as_str())
                .map_err(|_| AuthError::Unavailable)?;
        }
        identity
            .with_auth_session(self.info.id.as_str())
            .map_err(|_| AuthError::Unavailable)
    }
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

pub trait AuthSessionValidator: Send + Sync + 'static {
    fn valid<'a>(&'a self, session: &'a StoredAuthSession) -> AuthFuture<'a, bool>;
}
