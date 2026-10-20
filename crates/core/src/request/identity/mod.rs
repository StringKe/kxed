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
        Ok(Self {
            guard,
            subject,
            tenant: None,
            scheme,
            metadata: Arc::from([]),
            auth_session: None,
            credential_id: None,
            expires_at: None,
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

    pub fn is_expired_at(&self, now: SystemTime) -> bool {
        self.expires_at.is_some_and(|expires_at| now >= expires_at)
    }

    pub fn scheme(&self) -> &str {
        &self.scheme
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

/// 面向当前登录者的方法统一收 `impl AsRef<Identity>`，同时接受 `&Identity` 与 `ctx.require_identity()` 返回的 `Arc<Identity>`，
/// 并按身份的 guard 判定归属；只收账户 id 的方法（如账户表的 `set_password`）是运维命令与 seeder 的显式入口。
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
        }
    }
}

impl std::error::Error for IdentityError {}

/// 不合长度规则是确定结论，重发得到同样结果；按值来自调用方（命令参数、路径与请求体）归因为 400，
/// 值来自服务端存储或认证方时由调用处写 `.map_err(AppErr::invariant)?` 改成 `Settled` 的 500。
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
mod tests {
    use super::*;

    fn user() -> GuardName {
        GuardName::new("user").unwrap()
    }

    #[test]
    fn authentication_session_is_bounded_redacted_and_part_of_identity() {
        let identity = Identity::new(user(), "alice", "fly").unwrap();
        assert_eq!(identity.guard(), "user");
        assert_ne!(
            identity,
            Identity::new(GuardName::new("admin").unwrap(), "alice", "fly").unwrap()
        );
        let session = identity
            .clone()
            .with_auth_session("confidential-session-token")
            .unwrap();
        assert_ne!(identity, session);
        assert_eq!(session.auth_session(), Some("confidential-session-token"));
        assert!(!format!("{session:?}").contains("confidential-session-token"));
        assert!(identity.clone().with_auth_session("").is_err());
        assert!(identity.with_auth_session("x".repeat(257)).is_err());
    }

    #[test]
    fn clone_reuses_identity_allocations_and_metadata_is_bounded() {
        let identity = Identity::new(user(), "subject", "bearer")
            .unwrap()
            .with_tenant("tenant")
            .unwrap()
            .with_metadata([("role", "admin")])
            .unwrap();
        let cloned = identity.clone();
        assert!(Arc::ptr_eq(&identity.subject, &cloned.subject));
        assert!(Arc::ptr_eq(&identity.metadata, &cloned.metadata));
        assert_eq!(cloned.metadata("role"), Some("admin"));

        let entries = (0..=MAX_IDENTITY_METADATA_ENTRIES)
            .map(|index| (format!("key-{index}"), String::from("value")));
        assert_eq!(
            Identity::new(user(), "subject", "bearer")
                .unwrap()
                .with_metadata(entries),
            Err(IdentityError::TooManyMetadataEntries)
        );
        let long_key = "k".repeat(MAX_IDENTITY_METADATA_KEY_BYTES + 1);
        assert!(matches!(
            Identity::new(user(), "subject", "bearer")
                .unwrap()
                .with_metadata([(long_key, String::from("value"))]),
            Err(IdentityError::TooLong {
                field: "metadata key",
                ..
            })
        ));
    }

    #[test]
    fn the_same_subject_under_two_guards_is_two_uids() {
        let user = Identity::new(user(), "42", "bearer").unwrap();
        let staff = Identity::new(GuardName::new("staff").unwrap(), "42", "bearer").unwrap();
        assert_eq!(user.uid(), crate::Uid::from("user:42"));
        assert_ne!(user.uid(), staff.uid());
        assert_eq!(staff.uid(), crate::Uid::of(staff.guard(), "42"));
    }
}
