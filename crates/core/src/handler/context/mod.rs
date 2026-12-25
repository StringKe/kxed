mod after_response;
mod identity;
mod recheck;
mod route_url;
#[cfg(test)]
mod tests;

pub use crate::ctx::AppCtxAccess;
pub use after_response::AfterWork;

use crate::crypto::{AppKey, AppKeyRing};
use crate::handler::AppErr;
use crate::http::{extract::FromRequestParts, request::Parts};
use crate::plugin::AppState;
use crate::{ClientIp, ConfigError, ConfigRepository, ConfigSection, RequestContext, TenantId};
use recheck::ConnectionChecks;
use std::net::IpAddr;
use std::sync::Arc;
use std::time::{Duration, Instant, SystemTime};

/// handler 与 plugin 共用的应用上下文。只带 `AppState` 与可选的 `RequestContext`，让第三方 plugin 依赖 kxed-core 就能取到 state、config 与 identity。
#[derive(Clone)]
pub struct AppCtx {
    request: Option<RequestContext>,
    state: AppState,
    /// 长连接的上下文才有：这条连接上身份复查的节奏与上次复查的结果。
    connection: Option<Arc<ConnectionChecks>>,
    deadline: Option<Instant>,
    pub(crate) client_ip: Option<IpAddr>,
    /// 系统身份调用时显式给的租户，优先于身份里的租户；其余上下文为 `None`。
    tenant: Option<TenantId>,
    /// 持有 `ctx.after_response` 队列的 HTTP 请求；`rescoped` 换了 request scope 后仍登记到它。
    after_response: Option<RequestContext>,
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
            tenant: None,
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

    /// 换一份 request scope（新的身份），保留这条上下文的截止时刻、客户端地址与响应钩子。
    /// procedure 的 dispatch、task 与 resident 位置用它把已验证的调用方身份放进函数体拿到的 `&AppCtx`。
    /// `tenant` 是系统身份显式指定的租户，优先于身份里的租户。
    #[doc(hidden)]
    pub fn rescoped(&self, request: RequestContext, tenant: Option<TenantId>) -> Self {
        Self {
            request: Some(request),
            tenant,
            ..self.clone()
        }
    }

    /// 系统身份显式指定的租户；没有时为 `None`，按身份的租户判定。
    pub fn explicit_tenant(&self) -> Option<&TenantId> {
        self.tenant.as_ref()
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

    /// host 为长连接构造上下文时调用：连接存续期间每次 `require_identity`、`grants` 与 `require_*` 都按认证记录复查身份并记录活动，升级之后的登出、撤销与过期在下一次检查时返回 401，认证存储不可用返回 503。复查的间隔用 [`AppCtx::revalidate_every`] 调。
    pub fn on_connection(mut self) -> Self {
        self.connection = Some(Arc::default());
        self
    }

    /// 把这条长连接上的身份复查改成至多每 `interval` 一次：间隔内的检查只查本地到期，并复用上次读到的角色与权限，登出、撤销与授权变更最迟在下一个间隔生效。零是缺省，即每次检查都复查。不在长连接上的上下文没有这个节奏，调用不起作用。
    pub fn revalidate_every(&self, interval: Duration) {
        if let Some(connection) = &self.connection {
            connection.set_interval(interval);
        }
    }

    /// 从框架准入时写进请求扩展的 `RequestContext` 构造，与 handler 参数 `AppCtx` 同一结论；
    /// tonic 生成的 service 只拿到 `tonic::Request`，用 `request.extensions()` 调它。
    pub fn from_extensions(extensions: &crate::http::Extensions) -> Result<Self, AppErr> {
        let request = extensions
            .get::<RequestContext>()
            .ok_or_else(AppErr::request_context_unavailable)?;
        let mut ctx = Self::with_request(request.clone());
        ctx.client_ip = ClientIp::from_extensions(extensions).map(|ClientIp(ip)| ip);
        ctx.after_response = Some(request.clone());
        Ok(ctx)
    }

    /// 读取当前 HTTP 请求作用域内挂载的类型化附件（如站群层注入的 `SitePolicy`）；非 HTTP 请求返回 `None`。
    pub fn request_attachment<T: Send + Sync + 'static>(&self) -> Option<Arc<T>> {
        self.request.as_ref()?.attachment::<T>()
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

    /// 读取当前生效的应用主密钥（`app.key`）：优先取启动时挂载到 `AppState` 的 `AppKey`，
    /// 未单独挂载时从 `AppConfig` 解析；未配置 `app.key` 返回 500、code `app_key_missing`。
    /// 配合 `kxed::crypto::{encrypt_secret, decrypt_secret}` 或 `ctx.encrypt_secret*` / `ctx.decrypt_secret*` 使用。
    #[track_caller]
    pub fn app_key(&self) -> Result<AppKey, AppErr> {
        if let Some(key) = self.state::<AppKey>() {
            return Ok((*key).clone());
        }
        Ok(self.app_keyring()?.current().clone())
    }

    /// 读取应用密钥环（当前 `app.key` 在前、`app.previous_keys` 按配置顺序在后）：
    /// 优先取启动时挂载到 `AppState` 的 `AppKeyRing`，未单独挂载时从 `AppConfig` 解析；
    /// 未配置 `app.key` 返回 500、code `app_key_missing`。
    #[track_caller]
    pub fn app_keyring(&self) -> Result<AppKeyRing, AppErr> {
        crate::crypto::keyring_of(self)
    }

    fn repository(&self) -> std::result::Result<Arc<ConfigRepository>, ConfigError> {
        self.state::<ConfigRepository>()
            .ok_or(ConfigError::Unavailable)
    }

    pub fn request_context(&self) -> Option<&RequestContext> {
        self.request.as_ref()
    }

    /// 读取当前请求上下文绑定的规范化 IANA 时区名称；非 HTTP 请求或未设置时返回 `None`。
    pub fn timezone(&self) -> Option<&str> {
        self.request.as_ref().and_then(RequestContext::timezone)
    }

    /// 读取装配期注入 `AppState` 的 [`crate::event_bus::PluginEventBus`] 句柄。
    pub fn event_bus(&self) -> Option<crate::event_bus::PluginEventBus> {
        crate::event_bus::PluginEventBus::from_state(&self.state)
    }

    /// 统一授权判定与查询过滤入口（`core::auth::AuthHandle`）。
    pub fn auth(&self) -> crate::auth::AuthHandle<'_> {
        crate::auth::AuthHandle::new(self)
    }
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
