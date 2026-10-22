mod after_response;
mod recheck;
mod route_url;
#[cfg(test)]
mod tests;

pub use crate::ctx::AppCtxAccess;
pub use after_response::{AfterResponse, AfterWork};

use crate::access::{Grants, GuardAccessRegistry, IdentityRevalidation, Initiator};
use crate::handler::AppErr;
use crate::plugin::AppState;
use crate::{
    ClientIp, ConfigError, ConfigRepository, ConfigSection, Identity, IdentitySet, RequestContext,
};
use axum::{extract::FromRequestParts, http::request::Parts};
use recheck::ConnectionChecks;
use std::net::IpAddr;
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::Arc;
use std::time::{Duration, Instant, SystemTime};

/// handler 与 plugin 共用的应用上下文。只带 `AppState` 与可选的 `RequestContext`，
/// 让第三方 plugin 依赖 kxed-core 就能取到 state、config 与 identity。
#[derive(Clone)]
pub struct AppCtx {
    request: Option<RequestContext>,
    state: AppState,
    /// 长连接的上下文才有：这条连接上身份复查的节奏与上次复查的结果。
    connection: Option<Arc<ConnectionChecks>>,
    deadline: Option<Instant>,
    pub(crate) client_ip: Option<IpAddr>,
    after_response: Option<AfterResponse>,
}

impl AppCtx {
    /// 构造没有 request scope 的上下文，供 lifecycle 与后台任务使用。
    pub fn new(state: AppState) -> Self {
        Self {
            request: None,
            state,
            connection: None,
            deadline: None,
            client_ip: None,
            after_response: None,
        }
    }

    /// 从 request 构造上下文，state 直接沿用该 request 携带的同一份 `AppState`。
    pub fn with_request(request: RequestContext) -> Self {
        let state = request.app_state();
        Self {
            request: Some(request),
            ..Self::new(state)
        }
    }

    /// 给没有 request scope 的执行（Task）设截止时刻；与 request 自带的 deadline 同时存在时取较早者。
    #[must_use]
    pub fn with_deadline(mut self, deadline: Instant) -> Self {
        self.deadline = Some(deadline);
        self
    }

    /// 本次执行的截止时刻：HTTP 请求是准入时刻加 `server.http.handler_timeout`，Task 是提交时的 `deadline` 或 `timeout`；
    /// 都没有时为 `None`。出站调用按它约束每次尝试与重试。
    pub fn deadline(&self) -> Option<Instant> {
        let request = self.request.as_ref().and_then(RequestContext::deadline);
        match (self.deadline, request) {
            (Some(own), Some(request)) => Some(own.min(request)),
            (own, request) => own.or(request),
        }
    }

    /// 应用的当前时间，业务判断过期与时间窗时用它，测试里的 `TestClock` 能前移或冻结它。
    pub fn now(&self) -> SystemTime {
        crate::clock::now()
    }

    /// host 为长连接构造上下文时调用：连接存续期间每次 `require_identity`、`grants` 与 `require_*` 都按认证记录复查身份并记录活动，
    /// 升级之后的登出、撤销与过期在下一次检查时返回 401，认证存储不可用返回 503。复查的间隔用 [`AppCtx::revalidate_every`] 调。
    pub fn on_connection(mut self) -> Self {
        self.connection = Some(Arc::default());
        self
    }

    /// 把这条长连接上的身份复查改成至多每 `interval` 一次：间隔内的检查只查本地到期，并复用上次读到的角色与权限，
    /// 登出、撤销与授权变更最迟在下一个间隔生效。零是缺省，即每次检查都复查。不在长连接上的上下文没有这个节奏，调用不起作用。
    pub fn revalidate_every(&self, interval: Duration) {
        if let Some(connection) = &self.connection {
            connection.set_interval(interval);
        }
    }

    /// 从框架准入时写进请求扩展的 `RequestContext` 构造，与 handler 参数 `AppCtx` 同一结论；
    /// tonic 生成的 service 只拿到 `tonic::Request`，用 `request.extensions()` 调它。
    pub fn from_extensions(extensions: &axum::http::Extensions) -> Result<Self, AppErr> {
        let mut ctx = extensions
            .get::<RequestContext>()
            .cloned()
            .map(Self::with_request)
            .ok_or_else(AppErr::request_context_unavailable)?;
        ctx.client_ip = ClientIp::from_extensions(extensions).map(|ClientIp(ip)| ip);
        ctx.after_response = extensions.get::<AfterResponse>().cloned();
        Ok(ctx)
    }

    /// 发起请求的客户端 IP。HTTP 请求里与 handler 参数 [`ClientIp`] 同一个地址，WebSocket 连接上是握手请求的地址；
    /// Task、Cron、Event 与业务 TCP/UDP 的上下文没有 HTTP 请求，为 `None`。
    pub fn client_ip(&self) -> Option<IpAddr> {
        self.client_ip
    }

    pub fn app_state(&self) -> AppState {
        self.state.clone()
    }

    pub fn state<T>(&self) -> Option<Arc<T>>
    where
        T: Send + Sync + 'static,
    {
        self.state.get::<T>()
    }

    /// 缺失是装配错误而不是请求错误：返回 [`AppErr::wiring`] 的 500、code `state_not_registered`，类型名只写日志。
    #[track_caller]
    pub fn require_state<T>(&self) -> Result<Arc<T>, AppErr>
    where
        T: Send + Sync + 'static,
    {
        match self.state::<T>() {
            Some(state) => Ok(state),
            None if crate::command::CommandProcess::is_offline(&self.state) => {
                Err(AppErr::wiring(format_args!(
                    "state {} is not installed: this command is declared offline, which starts no plugin; remove `offline` from its command attribute to use plugin state",
                    std::any::type_name::<T>()
                ))
                .with_code("state_not_registered"))
            }
            None => Err(AppErr::wiring(format_args!(
                "state {} is not installed; provide it with App::new().provide(value) or a Plugin that calls PluginRun::provide",
                std::any::type_name::<T>()
            ))
            .with_code("state_not_registered")),
        }
    }

    pub fn config<T>(&self) -> std::result::Result<Arc<T>, ConfigError>
    where
        T: ConfigSection,
    {
        self.repository()?.config::<T>()
    }

    /// 本进程选定的配置环境（`KXED_ENV`），例如 `local`、`test`、`production`。
    pub fn environment(&self) -> std::result::Result<String, ConfigError> {
        Ok(self.repository()?.environment().to_owned())
    }

    fn repository(&self) -> std::result::Result<Arc<ConfigRepository>, ConfigError> {
        self.state::<ConfigRepository>()
            .ok_or(ConfigError::Unavailable)
    }

    pub fn request_context(&self) -> Option<&RequestContext> {
        self.request.as_ref()
    }

    pub fn identity(&self) -> Option<Arc<Identity>> {
        self.request.as_ref()?.identity()
    }

    pub fn identity_of(&self, guard: impl AsRef<str>) -> Option<Arc<Identity>> {
        self.request.as_ref()?.identity_of(guard)
    }

    pub fn identities(&self) -> Option<&IdentitySet> {
        self.request.as_ref()?.identities()
    }

    /// primary guard 的身份；没有身份时返回 401，认证存储不可用导致身份缺席时返回 503，与 `grants()` 同一判定。
    /// HTTP 请求直接返回准入时认证的身份；长连接上每次调用都按认证记录复查。
    pub async fn require_identity(&self) -> Result<Arc<Identity>, AppErr> {
        let identity = required(self.identity(), self.is_identity_unavailable())?;
        self.current(self.unexpired(identity)?).await
    }

    pub async fn require_identity_of(
        &self,
        guard: impl AsRef<str>,
    ) -> Result<Arc<Identity>, AppErr> {
        let guard = guard.as_ref();
        let identity = required(
            self.identity_of(guard),
            self.is_identity_unavailable_of(guard),
        )?;
        self.current(self.unexpired(identity)?).await
    }

    /// HTTP 请求的身份在准入时已查过到期，长连接上的身份可能在升级之后到期。
    fn unexpired(&self, identity: Arc<Identity>) -> Result<Arc<Identity>, AppErr> {
        if self.connection.is_some() && identity.is_expired_at(crate::clock::now()) {
            return Err(AppErr::unauthorized());
        }
        Ok(identity)
    }

    /// primary guard 的认证存储暂时不可用，身份因此缺席。
    pub fn is_identity_unavailable(&self) -> bool {
        self.request
            .as_ref()
            .is_some_and(RequestContext::is_identity_unavailable)
    }

    pub fn is_identity_unavailable_of(&self, guard: impl AsRef<str>) -> bool {
        self.request
            .as_ref()
            .is_some_and(|request| request.is_identity_unavailable_of(guard))
    }

    /// primary guard 身份的角色与权限；没有身份时返回 401，认证存储不可用导致身份缺席时返回 503。
    pub async fn grants(&self) -> Result<Grants, AppErr> {
        self.identity_grants(self.require_identity().await?).await
    }

    pub async fn grants_of(&self, guard: impl AsRef<str>) -> Result<Grants, AppErr> {
        self.identity_grants(self.require_identity_of(guard).await?)
            .await
    }

    /// 本地到期已查过；长连接上带认证记录的身份再经认证 plugin 复查并记录活动，定了间隔的连接在间隔内不再复查。
    async fn current(&self, identity: Arc<Identity>) -> Result<Arc<Identity>, AppErr> {
        let Some(connection) = &self.connection else {
            return Ok(identity);
        };
        let guard = identity.guard().as_str();
        let now = Instant::now();
        if connection.fresh(guard, now) {
            return Ok(identity);
        }
        if identity.auth_session().is_some() {
            let Some(revalidation) = self.state::<IdentityRevalidation>() else {
                return Err(AppErr::authentication_unavailable());
            };
            match revalidation
                .still_valid(identity.clone(), Initiator::Client)
                .await
            {
                Some(true) => {}
                Some(false) => {
                    connection.fail(guard);
                    return Err(AppErr::unauthorized());
                }
                None => return Err(AppErr::authentication_unavailable()),
            }
        }
        connection.pass(guard, now);
        Ok(identity)
    }

    pub async fn require_role(&self, role: &str) -> Result<(), AppErr> {
        self.grants().await?.require_role(role)
    }

    pub async fn require_permission(&self, permission: &str) -> Result<(), AppErr> {
        self.grants().await?.require_permission(permission)
    }

    /// 定了复查间隔的连接在间隔内复用上次读到的结果，不再调用来源。
    async fn identity_grants(&self, identity: Arc<Identity>) -> Result<Grants, AppErr> {
        let checks = self.connection.as_deref();
        let guard = identity.guard().as_str();
        if let Some(known) = checks.and_then(|checks| checks.grants(guard, Instant::now())) {
            return Ok(known);
        }
        let grants = self.read_grants(&identity).await?;
        if let Some(checks) = checks {
            checks.remember(guard, Instant::now(), &grants);
        }
        Ok(grants)
    }

    pub(crate) async fn read_grants(&self, identity: &Identity) -> Result<Grants, AppErr> {
        let Some(registry) = self.state::<GuardAccessRegistry>() else {
            static LOGGED: AtomicBool = AtomicBool::new(false);
            if !LOGGED.swap(true, Ordering::Relaxed) {
                tracing::warn!(
                    guard = %identity.guard(),
                    "no authentication plugin publishes GuardAccess, so every require_role or require_permission is denied; register AuthPlugin with with_access, or use FlyAccountPlugin::seaorm(..).with_access when that entry owns authentication"
                );
            }
            return Ok(Grants::default());
        };
        registry.diagnose_grants(identity).await.map_err(|failure| {
            // 响应不带原因；只用 require_* 的应用靠这条日志看到是哪个 guard 的来源故障或数据不合规。
            let guard = identity.guard();
            if let Some(suppressed) = registry.admit_unavailable_log(guard.as_str()) {
                tracing::warn!(
                    guard = %guard,
                    error = %failure.error,
                    timed_out = failure.timed_out,
                    elapsed_ms = failure.elapsed.as_millis() as u64,
                    suppressed,
                    "authorization unavailable"
                );
            }
            AppErr::from(failure.error)
        })
    }
}

fn required(identity: Option<Arc<Identity>>, unavailable: bool) -> Result<Arc<Identity>, AppErr> {
    identity.ok_or_else(|| {
        if unavailable {
            AppErr::authentication_unavailable()
        } else {
            AppErr::unauthorized()
        }
    })
}

/// [`AppCtxAccess`] 与各能力的扩展 trait 都对 `AsRef<AppCtx>` 实现，任何上下文都能直接调用。
impl AsRef<AppCtx> for AppCtx {
    fn as_ref(&self) -> &AppCtx {
        self
    }
}

/// `#[tracing::instrument]` 记录全部参数，`#[dispatch]` 首参是 `&AppCtx`，只输出是否带 request scope。
impl std::fmt::Debug for AppCtx {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("AppCtx")
            .field("request_scoped", &self.request.is_some())
            .finish_non_exhaustive()
    }
}

impl<S> FromRequestParts<S> for AppCtx
where
    S: Send + Sync,
{
    type Rejection = AppErr;

    async fn from_request_parts(
        parts: &mut Parts,
        _state: &S,
    ) -> std::result::Result<Self, Self::Rejection> {
        Self::from_extensions(&parts.extensions)
    }
}
