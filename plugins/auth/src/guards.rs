use crate::{AuthSessionValidator, AuthSessions, AuthStore, GuardPathConfig};
use kxed_core::access::GuardAccess;
use kxed_core::{GuardName, GuardNameError};
use std::collections::{BTreeMap, BTreeSet};
use std::sync::Arc;

/// 一套用户体系的声明：名字、认证记录存储、账户 validator、角色权限来源与是否接受 cookie 登录。
#[derive(Default)]
pub struct AuthGuard {
    pub(crate) name: Option<GuardName>,
    pub(crate) store: Option<Arc<dyn AuthStore>>,
    pub(crate) validator: Option<Arc<dyn AuthSessionValidator>>,
    pub(crate) access: Option<Arc<dyn GuardAccess>>,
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

    pub fn with_access(mut self, access: Arc<dyn GuardAccess>) -> Self {
        self.access = Some(access);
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
        self.store.is_none() && self.validator.is_none() && self.access.is_none()
    }
}

/// 已声明的 guard 与其中启用认证记录的 `AuthSessions`，对应 sa-token 的多账号体系管理。
pub struct AuthGuards {
    default: GuardName,
    declared: BTreeSet<GuardName>,
    guards: BTreeMap<GuardName, Arc<AuthSessions>>,
    paths: Vec<(Arc<str>, GuardName)>,
}

impl AuthGuards {
    pub(crate) fn new(
        default: GuardName,
        declared: BTreeSet<GuardName>,
        guards: BTreeMap<GuardName, Arc<AuthSessions>>,
        paths: &[GuardPathConfig],
    ) -> Self {
        let mut paths = paths
            .iter()
            .map(|rule| (Arc::<str>::from(rule.prefix.as_str()), rule.guard.clone()))
            .collect::<Vec<_>>();
        paths.sort_by_key(|(prefix, _)| std::cmp::Reverse(prefix.len()));
        Self {
            default,
            declared,
            guards,
            paths,
        }
    }

    pub fn default_guard(&self) -> &GuardName {
        &self.default
    }

    /// 路径的 primary guard：`auth.guard_paths` 最长前缀优先，未匹配时为默认 guard。
    pub fn guard_for_path(&self, path: &str) -> &GuardName {
        self.paths
            .iter()
            .find(|(prefix, _)| crate::layer::path_matches(path, prefix))
            .map_or(&self.default, |(_, guard)| guard)
    }

    /// 包括没有认证记录、只接受 JWT 的 guard。
    pub fn is_declared(&self, guard: &str) -> bool {
        self.declared.contains(guard)
    }

    pub fn declared(&self) -> impl Iterator<Item = &GuardName> {
        self.declared.iter()
    }

    pub fn get(&self, guard: &str) -> Option<&Arc<AuthSessions>> {
        self.guards.get(guard)
    }

    pub fn iter(&self) -> impl Iterator<Item = &Arc<AuthSessions>> {
        self.guards.values()
    }
}
