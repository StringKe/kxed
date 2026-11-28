use super::{Grants, GrantsError};
use crate::{AppErr, CallFailure, FailureClass, GuardName, Identity, StatusCode};
use std::collections::{BTreeMap, BTreeSet};
use std::future::Future;
use std::pin::Pin;
use std::sync::{Arc, Mutex, PoisonError};
use std::time::{Duration, Instant};

/// 应用为一个 guard 提供角色与权限，实现方写 `async fn grants`。每次授权检查都会调用，需要缓存时由实现自己缓存。
pub trait GuardAccess: Send + Sync + 'static {
    fn grants(
        &self,
        identity: &Identity,
    ) -> impl Future<Output = Result<Grants, AccessError>> + Send;

    /// 身份刚由认证 plugin 与认证记录核对过时的入口（长连接上 `require_*` 的复查通过之后）。
    /// 包装认证记录的来源可据此省去重复读取；缺省同 [`GuardAccess::grants`]。
    fn verified_grants(
        &self,
        identity: &Identity,
    ) -> impl Future<Output = Result<Grants, AccessError>> + Send {
        self.grants(identity)
    }
}

/// builder 收 `impl GuardAccess`；同一个来源要注册到多个 guard 时传 `Arc` 进来。
impl<T: GuardAccess> GuardAccess for Arc<T> {
    fn grants(
        &self,
        identity: &Identity,
    ) -> impl Future<Output = Result<Grants, AccessError>> + Send {
        GuardAccess::grants(&**self, identity)
    }

    fn verified_grants(
        &self,
        identity: &Identity,
    ) -> impl Future<Output = Result<Grants, AccessError>> + Send {
        GuardAccess::verified_grants(&**self, identity)
    }
}

type GrantsFuture<'a> = Pin<Box<dyn Future<Output = Result<Grants, AccessError>> + Send + 'a>>;

/// 返回 `impl Future` 的 trait 不能做成 trait object，注册表与认证 plugin 经这一层装箱持有来源。
trait ErasedGuardAccess: Send + Sync + 'static {
    fn grants<'a>(&'a self, identity: &'a Identity) -> GrantsFuture<'a>;
    fn verified_grants<'a>(&'a self, identity: &'a Identity) -> GrantsFuture<'a>;
}

impl<A: GuardAccess> ErasedGuardAccess for A {
    fn grants<'a>(&'a self, identity: &'a Identity) -> GrantsFuture<'a> {
        Box::pin(GuardAccess::grants(self, identity))
    }

    fn verified_grants<'a>(&'a self, identity: &'a Identity) -> GrantsFuture<'a> {
        Box::pin(GuardAccess::verified_grants(self, identity))
    }
}

/// 已装箱、可 clone 的 [`GuardAccess`]，认证 plugin 在 builder 与注册表之间传递来源时使用。
#[derive(Clone)]
pub struct SharedGuardAccess(Arc<dyn ErasedGuardAccess>);

impl SharedGuardAccess {
    pub fn new(access: impl GuardAccess) -> Self {
        Self(Arc::new(access))
    }
}

impl GuardAccess for SharedGuardAccess {
    async fn grants(&self, identity: &Identity) -> Result<Grants, AccessError> {
        ErasedGuardAccess::grants(&*self.0, identity).await
    }

    async fn verified_grants(&self, identity: &Identity) -> Result<Grants, AccessError> {
        ErasedGuardAccess::verified_grants(&*self.0, identity).await
    }
}

/// `Unavailable` 是来源故障（503，可重试）；`InvalidGrants` 是来源数据不符合 [`Grants::new`] 的约束（500，重试不会成功）。
/// 来源里写 `Ok(Grants::new(roles, permissions)?)` 即按后者上报。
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

/// [`GuardAccessRegistry::diagnose_grants`] 的失败细节；对外响应仍只按 `error` 处理。
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct AccessDiagnosticError {
    pub error: AccessError,
    /// 来源超过注册期限未返回，而不是自己返回了错误。
    pub timed_out: bool,
    pub elapsed: Duration,
}

/// 各 guard 的 `GuardAccess` 与单次调用期限，由认证 plugin 发布到 `AppState`。
#[derive(Default)]
pub struct GuardAccessRegistry {
    sources: BTreeMap<GuardName, RegisteredAccess>,
    unsourced_logged: Mutex<BTreeSet<GuardName>>,
}

struct RegisteredAccess {
    source: SharedGuardAccess,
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
        source: SharedGuardAccess,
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

    pub fn contains(&self, guard: impl AsRef<str>) -> bool {
        self.sources.contains_key(guard.as_ref())
    }

    /// 身份所属 guard 没有注册来源时没有任何角色与权限。
    /// 超过注册期限按 `Unavailable` 处理，所有授权入口因此共用同一个上限。
    pub async fn grants(&self, identity: &Identity) -> Result<Grants, AccessError> {
        self.diagnose_grants(identity)
            .await
            .map_err(|failure| failure.error)
    }

    /// 与 [`Self::grants`] 相同，失败时另给出是否超过注册期限与耗时，供日志区分慢依赖与故障依赖。
    pub async fn diagnose_grants(
        &self,
        identity: &Identity,
    ) -> Result<Grants, AccessDiagnosticError> {
        self.diagnose(identity, false).await
    }

    /// 与 [`Self::diagnose_grants`] 相同，身份刚与认证记录核对过时用，来源走 [`GuardAccess::verified_grants`]。
    pub async fn diagnose_verified_grants(
        &self,
        identity: &Identity,
    ) -> Result<Grants, AccessDiagnosticError> {
        self.diagnose(identity, true).await
    }

    async fn diagnose(
        &self,
        identity: &Identity,
        verified: bool,
    ) -> Result<Grants, AccessDiagnosticError> {
        let Some(access) = self.sources.get(identity.guard().as_str()) else {
            self.log_unsourced(identity.guard());
            return Ok(Grants::default());
        };
        let started = tokio::time::Instant::now();
        let read = async {
            match verified {
                true => GuardAccess::verified_grants(&access.source, identity).await,
                false => GuardAccess::grants(&access.source, identity).await,
            }
        };
        let (error, timed_out) = match tokio::time::timeout(access.timeout, read).await {
            Ok(Ok(grants)) => return Ok(grants),
            Ok(Err(error)) => (error, false),
            Err(_) => (AccessError::Unavailable, true),
        };
        Err(AccessDiagnosticError {
            error,
            timed_out,
            elapsed: started.elapsed(),
        })
    }

    /// 授权依赖故障期间每个请求都会失败，逐条 warn 随请求量放大：每个 guard 每个窗口只放行一条，返回 `Some(窗口内省略的次数)` 表示本次应写日志。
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

    /// 漏写 `with_access` 时每个角色与权限检查都是 403，每个 guard 只写一条 warn 指出原因。
    fn log_unsourced(&self, guard: &GuardName) {
        let mut logged = self
            .unsourced_logged
            .lock()
            .unwrap_or_else(PoisonError::into_inner);
        if logged.insert(guard.clone()) {
            tracing::warn!(
                guard = %guard,
                "guard has no GuardAccess source, so it has no roles or permissions and every require_role or require_permission is denied; register one with AuthPlugin::with_access or AuthGuard::with_access, or with FlyAccountPlugin::seaorm(..).with_access when that entry owns authentication"
            );
        }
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

impl std::fmt::Display for AccessDiagnosticError {
    fn fmt(&self, formatter: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        let elapsed = self.elapsed.as_millis();
        match self.timed_out {
            true => write!(formatter, "{} after timing out in {elapsed} ms", self.error),
            false => write!(formatter, "{} after {elapsed} ms", self.error),
        }
    }
}

impl std::error::Error for AccessDiagnosticError {}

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
