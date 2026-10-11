use super::{Grants, GrantsError};
use crate::{AppErr, CallFailure, FailureClass, GuardName, Identity, StatusCode};
use std::collections::BTreeMap;
use std::future::Future;
use std::pin::Pin;
use std::sync::{Arc, Mutex, PoisonError};
use std::time::{Duration, Instant};

pub type AccessFuture<'a> = Pin<Box<dyn Future<Output = Result<Grants, AccessError>> + Send + 'a>>;

/// 应用为一个 guard 提供角色与权限。每次授权检查都会调用，需要缓存时由实现自己缓存。
pub trait GuardAccess: Send + Sync + 'static {
    fn grants<'a>(&'a self, identity: &'a Identity) -> AccessFuture<'a>;
}

/// builder 收 `impl GuardAccess`；同一个来源要注册到多个 guard 时传 `Arc` 进来。
impl<T: GuardAccess + ?Sized> GuardAccess for Arc<T> {
    fn grants<'a>(&'a self, identity: &'a Identity) -> AccessFuture<'a> {
        (**self).grants(identity)
    }
}

/// `Unavailable` 是来源故障（503，可重试）；`InvalidGrants` 是来源数据不符合 [`Grants::new`] 的约束（500，重试不会成功）。
/// 来源里写 `Grants::new(roles, permissions)?` 即按后者上报。
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
#[non_exhaustive]
pub enum AccessError {
    Unavailable,
    InvalidGrants(GrantsError),
}

impl From<GrantsError> for AccessError {
    fn from(error: GrantsError) -> Self {
        Self::InvalidGrants(error)
    }
}

/// [`GuardAccessRegistry::grants_detailed`] 的失败细节；对外响应仍只按 `error` 处理。
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct AccessFailure {
    pub error: AccessError,
    /// 来源超过注册期限未返回，而不是自己返回了错误。
    pub timed_out: bool,
    pub elapsed: Duration,
}

/// 各 guard 的 `GuardAccess` 与单次调用期限，由认证 plugin 发布到 `AppState`。
#[derive(Default)]
pub struct GuardAccessRegistry {
    sources: BTreeMap<GuardName, RegisteredAccess>,
}

struct RegisteredAccess {
    source: Arc<dyn GuardAccess>,
    timeout: Duration,
    log: Mutex<LogWindow>,
}

const LOG_WINDOW: Duration = Duration::from_secs(10);

#[derive(Default)]
struct LogWindow {
    logged_at: Option<Instant>,
    suppressed: u64,
}

impl GuardAccessRegistry {
    pub fn new() -> Self {
        Self::default()
    }

    /// 同一 guard 只能注册一次，返回 false 表示已存在。
    pub fn register(
        &mut self,
        guard: GuardName,
        source: Arc<dyn GuardAccess>,
        timeout: Duration,
    ) -> bool {
        match self.sources.entry(guard) {
            std::collections::btree_map::Entry::Occupied(_) => false,
            std::collections::btree_map::Entry::Vacant(entry) => {
                entry.insert(RegisteredAccess {
                    source,
                    timeout,
                    log: Mutex::default(),
                });
                true
            }
        }
    }

    pub fn contains(&self, guard: &str) -> bool {
        self.sources.contains_key(guard)
    }

    /// 身份所属 guard 没有注册来源时没有任何角色与权限。
    /// 超过注册期限按 `Unavailable` 处理，所有授权入口因此共用同一个上限。
    pub async fn grants(&self, identity: &Identity) -> Result<Grants, AccessError> {
        self.grants_detailed(identity)
            .await
            .map_err(|failure| failure.error)
    }

    /// 与 [`Self::grants`] 相同，失败时另给出是否超过注册期限与耗时，供日志区分慢依赖与故障依赖。
    pub async fn grants_detailed(&self, identity: &Identity) -> Result<Grants, AccessFailure> {
        let Some(access) = self.sources.get(identity.guard().as_str()) else {
            return Ok(Grants::default());
        };
        let started = tokio::time::Instant::now();
        let (error, timed_out) =
            match tokio::time::timeout(access.timeout, access.source.grants(identity)).await {
                Ok(Ok(grants)) => return Ok(grants),
                Ok(Err(error)) => (error, false),
                Err(_) => (AccessError::Unavailable, true),
            };
        Err(AccessFailure {
            error,
            timed_out,
            elapsed: started.elapsed(),
        })
    }

    /// 授权依赖故障期间每个请求都会失败，逐条 warn 随请求量放大：每个 guard 每个窗口只放行一条，
    /// 返回 `Some(窗口内省略的次数)` 表示本次应写日志。
    pub(crate) fn admit_unavailable_log(&self, guard: &str) -> Option<u64> {
        let access = self.sources.get(guard)?;
        let mut window = access.log.lock().unwrap_or_else(PoisonError::into_inner);
        let now = Instant::now();
        if window
            .logged_at
            .is_some_and(|logged_at| now.duration_since(logged_at) < LOG_WINDOW)
        {
            window.suppressed += 1;
            return None;
        }
        window.logged_at = Some(now);
        Some(std::mem::take(&mut window.suppressed))
    }
}

impl std::fmt::Display for AccessError {
    fn fmt(&self, formatter: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        match self {
            Self::Unavailable => formatter.write_str("authorization grants are unavailable"),
            Self::InvalidGrants(error) => {
                write!(formatter, "authorization grants are invalid: {error}")
            }
        }
    }
}

impl std::error::Error for AccessError {}

impl CallFailure for AccessError {
    fn code(&self) -> &'static str {
        match self {
            Self::Unavailable => "authorization_unavailable",
            Self::InvalidGrants(_) => "authorization_invalid_grants",
        }
    }

    fn class(&self) -> FailureClass {
        match self {
            Self::Unavailable => FailureClass::NotExecuted,
            Self::InvalidGrants(_) => FailureClass::Settled,
        }
    }
}

/// 两种失败对外都不带原因，guard 与原因只进日志。
impl From<AccessError> for AppErr {
    fn from(error: AccessError) -> Self {
        match error {
            AccessError::Unavailable => AppErr::authorization_unavailable(),
            AccessError::InvalidGrants(_) => AppErr::new(
                StatusCode::INTERNAL_SERVER_ERROR,
                "authorization grants are invalid",
            )
            .with_code(error.code())
            .with_failure(&error),
        }
    }
}
