use crate::{AuthSessionValidator, AuthSessions, AuthStore};
use kxed_core::{GuardName, GuardNameError};
use std::collections::BTreeMap;
use std::sync::Arc;

/// 一套用户体系的声明：名字、认证记录存储、账户 validator 与是否接受 cookie 登录。
#[derive(Default)]
pub struct AuthGuard {
    pub(crate) name: Option<GuardName>,
    pub(crate) store: Option<Arc<dyn AuthStore>>,
    pub(crate) validator: Option<Arc<dyn AuthSessionValidator>>,
    #[cfg(feature = "session")]
    pub(crate) sessions: bool,
}

impl AuthGuard {
    pub fn new(name: &str) -> Result<Self, GuardNameError> {
        Ok(Self {
            name: Some(GuardName::new(name)?),
            ..Self::default()
        })
    }

    pub fn with_store(mut self, store: Arc<dyn AuthStore>) -> Self {
        self.store = Some(store);
        self
    }

    pub fn with_validator(mut self, validator: Arc<dyn AuthSessionValidator>) -> Self {
        self.validator = Some(validator);
        self
    }

    #[cfg(feature = "session")]
    pub fn with_sessions(mut self) -> Self {
        self.sessions = true;
        self
    }

    pub(crate) fn is_empty(&self) -> bool {
        #[cfg(feature = "session")]
        if self.sessions {
            return false;
        }
        self.store.is_none() && self.validator.is_none()
    }
}

/// 已启用认证记录的各 guard，供业务按 guard 取 `AuthSessions`，对应 sa-token 的多账号体系管理。
pub struct AuthGuards {
    default: GuardName,
    guards: BTreeMap<GuardName, Arc<AuthSessions>>,
}

impl AuthGuards {
    pub(crate) fn new(default: GuardName, guards: BTreeMap<GuardName, Arc<AuthSessions>>) -> Self {
        Self { default, guards }
    }

    pub fn default_guard(&self) -> &GuardName {
        &self.default
    }

    pub fn get(&self, guard: &str) -> Option<&Arc<AuthSessions>> {
        self.guards.get(guard)
    }

    pub fn iter(&self) -> impl Iterator<Item = &Arc<AuthSessions>> {
        self.guards.values()
    }
}
