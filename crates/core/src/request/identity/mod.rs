use super::GuardName;
use std::collections::HashSet;
use std::fmt::{Display, Formatter};
use std::sync::Arc;
use std::time::SystemTime;

mod wire;

pub use wire::{decode_framework_payload, TaskIdentity};

pub const MAX_IDENTITY_METADATA_ENTRIES: usize = 16;
pub const MAX_IDENTITY_METADATA_KEY_BYTES: usize = 64;
pub const MAX_IDENTITY_METADATA_VALUE_BYTES: usize = 256;
pub const MAX_IDENTITY_ABILITIES: usize = 64;
const MAX_SUBJECT_BYTES: usize = 256;
const MAX_TENANT_BYTES: usize = 256;
const MAX_SCHEME_BYTES: usize = 64;

type MetadataEntry = (Arc<str>, Arc<str>);

/// 认证身份。发起方用 [`Identity::for_task`] 把它放进 Task payload，Task 里交给 `ctx.authorize_as`；
/// 序列化只带 guard、subject、tenant、scheme 与 metadata，认证会话、凭据标识与到期时刻不出进程，规则见 `wire` 模块。
#[derive(Clone, PartialEq, Eq)]
pub struct Identity {
    guard: GuardName,
    subject: Arc<str>,
    tenant: Option<Arc<str>>,
    scheme: Arc<str>,
    metadata: Arc<[MetadataEntry]>,
    auth_session: Option<Arc<str>>,
    credential_id: Option<Arc<str>>,
    expires_at: Option<SystemTime>,
    impersonator: Option<Arc<Identity>>,
    abilities: Option<Arc<[Arc<str>]>>,
    cookie_session: bool,
}

impl Identity {
    pub fn new(
        guard: GuardName,
        subject: impl Into<Arc<str>>,
        scheme: impl Into<Arc<str>>,
    ) -> Result<Self, IdentityError> {
        let subject = subject.into();
        let scheme = scheme.into();
        validate_field("subject", &subject, MAX_SUBJECT_BYTES)?;
        validate_field("scheme", &scheme, MAX_SCHEME_BYTES)?;
        let cookie_session = &*scheme == Self::SESSION_SCHEME;
        Ok(Self {
            guard,
            subject,
            tenant: None,
            scheme,
            metadata: Arc::from([]),
            auth_session: None,
            credential_id: None,
            expires_at: None,
            impersonator: None,
            abilities: None,
            cookie_session,
        })
    }

    pub fn with_tenant(mut self, tenant: impl Into<Arc<str>>) -> Result<Self, IdentityError> {
        let tenant = tenant.into();
        validate_field("tenant", &tenant, MAX_TENANT_BYTES)?;
        self.tenant = Some(tenant);
        Ok(self)
    }

    pub fn with_metadata<I, K, V>(mut self, entries: I) -> Result<Self, IdentityError>
    where
        I: IntoIterator<Item = (K, V)>,
        K: Into<Arc<str>>,
        V: Into<Arc<str>>,
    {
        let mut metadata = Vec::new();
        let mut keys = HashSet::new();
        for (key, value) in entries {
            if metadata.len() == MAX_IDENTITY_METADATA_ENTRIES {
                return Err(IdentityError::TooManyMetadataEntries);
            }
            let key = key.into();
            let value = value.into();
            validate_field("metadata key", &key, MAX_IDENTITY_METADATA_KEY_BYTES)?;
            validate_field("metadata value", &value, MAX_IDENTITY_METADATA_VALUE_BYTES)?;
            if !keys.insert(key.clone()) {
                return Err(IdentityError::DuplicateMetadataKey(key));
            }
            metadata.push((key, value));
        }
        self.metadata = metadata.into();
        Ok(self)
    }

    pub fn guard(&self) -> &GuardName {
        &self.guard
    }

    pub fn subject(&self) -> &str {
        &self.subject
    }

    /// 这个身份的连接 uid，见 [`crate::Uid::of`]：`bind`、`push` 与 `disconnect_user` 按它定位同一个人。
    pub fn uid(&self) -> crate::Uid {
        crate::Uid::of(&self.guard, &self.subject)
    }

    pub(crate) fn subject_arc(&self) -> &Arc<str> {
        &self.subject
    }

    pub fn tenant(&self) -> Option<&str> {
        self.tenant.as_deref()
    }

    pub fn with_auth_session(
        mut self,
        session: impl Into<Arc<str>>,
    ) -> Result<Self, IdentityError> {
        let session = session.into();
        validate_field("auth session", &session, MAX_IDENTITY_METADATA_VALUE_BYTES)?;
        self.auth_session = Some(session);
        Ok(self)
    }

    pub fn auth_session(&self) -> Option<&str> {
        self.auth_session.as_deref()
    }

    /// 自包含凭据自身的标识（如 JWT 的 `jti`），用来区分同一账户的两张凭据；它不是服务端记录，不触发存储复查。
    pub fn with_credential_id(mut self, id: impl Into<Arc<str>>) -> Result<Self, IdentityError> {
        let id = id.into();
        validate_field("credential id", &id, MAX_IDENTITY_METADATA_VALUE_BYTES)?;
        self.credential_id = Some(id);
        Ok(self)
    }

    pub fn credential_id(&self) -> Option<&str> {
        self.credential_id.as_deref()
    }

    /// 自包含凭据（如 JWT）没有服务端认证记录，长连接只能按凭据自身的到期时刻复查。
    pub fn with_expires_at(mut self, expires_at: SystemTime) -> Self {
        self.expires_at = Some(expires_at);
        self
    }

    pub fn expires_at(&self) -> Option<SystemTime> {
        self.expires_at
    }

    /// 模拟登录时由认证方写入真实操作者；操作者自己不能再带模拟者，模拟会话不能再模拟。
    pub fn with_impersonator(mut self, impersonator: Identity) -> Result<Self, IdentityError> {
        if impersonator.impersonator.is_some() {
            return Err(IdentityError::NestedImpersonation);
        }
        self.impersonator = Some(Arc::new(impersonator));
        Ok(self)
    }

    /// 模拟登录时的真实操作者，审计列记的是它；`self` 是被模拟的账户，授权按 `self` 判定。
    pub fn impersonator(&self) -> Option<&Identity> {
        self.impersonator.as_deref()
    }

    pub fn is_expired_at(&self, now: SystemTime) -> bool {
        self.expires_at.is_some_and(|expires_at| now >= expires_at)
    }

    /// 受限 token 的权限上限。随 [`Identity::for_task`] 进入 Task 与跨进程执行，那里没有认证记录可查，授权按它收窄。
    pub fn with_abilities(
        mut self,
        abilities: impl IntoIterator<Item = impl Into<Arc<str>>>,
    ) -> Result<Self, IdentityError> {
        let abilities: Vec<Arc<str>> = abilities.into_iter().map(Into::into).collect();
        if abilities.len() > MAX_IDENTITY_ABILITIES {
            return Err(IdentityError::TooManyAbilities);
        }
        for ability in &abilities {
            validate_field("ability", ability, MAX_IDENTITY_METADATA_VALUE_BYTES)?;
        }
        self.abilities = Some(abilities.into());
        Ok(self)
    }

    pub fn abilities(&self) -> Option<&[Arc<str>]> {
        self.abilities.as_deref()
    }

    pub fn scheme(&self) -> &str {
        &self.scheme
    }

    /// cookie 会话的 scheme，认证 plugin 签发的会话记录用它；Bearer 与 token 身份是别的值。
    pub const SESSION_SCHEME: &'static str = "session";

    /// 标记该身份由浏览器自动携带的 Cookie（如桌面 sd 页面句柄）建立，传输层据此强制同源检查。
    #[must_use]
    pub fn as_cookie_session(mut self) -> Self {
        self.cookie_session = true;
        self
    }

    /// 身份来自浏览器自动携带的 cookie 会话：跨站请求能借用它，所以要做 CSRF 判定；Bearer 身份由脚本显式带上，不需要。
    pub fn is_cookie_session(&self) -> bool {
        self.cookie_session || &*self.scheme == Self::SESSION_SCHEME
    }

    pub fn metadata(&self, key: &str) -> Option<&str> {
        self.metadata
            .iter()
            .find_map(|(current, value)| (current.as_ref() == key).then_some(value.as_ref()))
    }

    pub fn metadata_len(&self) -> usize {
        self.metadata.len()
    }
}

/// 面向当前登录者的方法统一收 `impl AsRef<Identity>`，同时接受 `&Identity` 与 `ctx.require_identity()` 返回的 `Arc<Identity>`，并按身份的 guard 判定归属；只收账户 id 的方法（如账户表的 `set_password`）是运维命令与 seeder 的显式入口。
impl AsRef<Identity> for Identity {
    fn as_ref(&self) -> &Identity {
        self
    }
}

impl std::fmt::Debug for Identity {
    fn fmt(&self, formatter: &mut Formatter<'_>) -> std::fmt::Result {
        formatter
            .debug_struct("Identity")
            .field("guard", &self.guard)
            .field("subject", &self.subject)
            .field("tenant", &self.tenant)
            .field("scheme", &self.scheme)
            .field("metadata", &self.metadata)
            .field(
                "auth_session",
                &self.auth_session.as_ref().map(|_| "[REDACTED]"),
            )
            .field("credential_id", &self.credential_id)
            .field("expires_at", &self.expires_at)
            .field("impersonator", &self.impersonator)
            .field("abilities", &self.abilities)
            .finish()
    }
}

fn validate_field(field: &'static str, value: &str, limit: usize) -> Result<(), IdentityError> {
    if value.is_empty() {
        return Err(IdentityError::Empty(field));
    }
    if value.len() > limit {
        return Err(IdentityError::TooLong { field, limit });
    }
    Ok(())
}

#[derive(Clone, Debug, PartialEq, Eq)]
#[non_exhaustive]
pub enum IdentityError {
    Empty(&'static str),
    TooLong { field: &'static str, limit: usize },
    TooManyMetadataEntries,
    DuplicateMetadataKey(Arc<str>),
    NestedImpersonation,
    TooManyAbilities,
}

impl Display for IdentityError {
    fn fmt(&self, formatter: &mut Formatter<'_>) -> std::fmt::Result {
        match self {
            Self::Empty(field) => write!(formatter, "identity {field} must not be empty"),
            Self::TooLong { field, limit } => {
                write!(formatter, "identity {field} must be <= {limit} bytes")
            }
            Self::TooManyMetadataEntries => write!(
                formatter,
                "identity metadata must contain <= {MAX_IDENTITY_METADATA_ENTRIES} entries"
            ),
            Self::DuplicateMetadataKey(key) => {
                write!(formatter, "identity metadata key {key:?} is duplicated")
            }
            Self::NestedImpersonation => {
                write!(formatter, "an impersonated identity cannot impersonate")
            }
            Self::TooManyAbilities => write!(
                formatter,
                "identity abilities must contain <= {MAX_IDENTITY_ABILITIES} entries"
            ),
        }
    }
}

impl std::error::Error for IdentityError {}

/// 不合长度规则是确定结论，重发得到同样结果；按值来自调用方（命令参数、路径与请求体）归因为 400，值来自服务端存储或认证方时由调用处写 `.map_err(AppErr::invariant)?` 改成 `Settled` 的 500。
impl crate::CallFailure for IdentityError {
    fn code(&self) -> &'static str {
        "invalid_identity"
    }

    fn class(&self) -> crate::FailureClass {
        crate::FailureClass::Settled
    }
}

/// handler、命令与 Task 里 `TenantId::trusted(value)?` 与 `Identity::new(..)?` 直接按 400 返回。
impl From<IdentityError> for crate::AppErr {
    fn from(error: IdentityError) -> Self {
        crate::call_failure_error_of(&error, crate::StatusCode::BAD_REQUEST)
    }
}

#[cfg(test)]
mod tests;
