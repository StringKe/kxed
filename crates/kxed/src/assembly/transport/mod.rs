mod bind;
mod conflicts;
mod exposure;
mod spawn;
mod startup_log;
mod supervisor;

use super::{MailboxPlugin, RuntimeViewState};
use crate::app::Listeners;
use crate::plugin::{Plugin, PluginBuild, PluginDeclaration, PluginResult, PluginRun, PluginStop};
use crate::plugin::{PluginError, PluginId};
use crate::protocol::http::grpc_stream::GrpcDrain;
use crate::protocol::MAX_TCP_PAYLOAD;
use crate::runtime::{HttpServeConfig, ListenerBinds, Runtime, RuntimeConfigParts, WsRoute};
use crate::{App, ConfigRepository, Router, TcpService, UdpService, WsRoutes};
use bind::PendingTransport;
use std::collections::BTreeMap;
use std::net::SocketAddr;
use std::sync::atomic::Ordering;
use std::sync::Arc;
use supervisor::{supervise, transport_tasks_healthy};

/// 每连接的 TCP 读缓冲与自定义 codec 的 scratch buffer 都按 `max_frame_len` 增长，
/// 且都不计入 outbound 字节预算；上界让「连接数 x 每连接内存」有确定的上限。
pub const MAX_TCP_FRAME_LEN: usize = 4 * MAX_TCP_PAYLOAD;

/// 在途 HTTP 请求与已建 HTTP 连接的 graceful 等待共用总窗口切出的一小段，
/// 卡住的 handler 或不结束的 SSE 吃不掉后面实体 deactivate 的预算。
const HTTP_DRAIN_FRACTION: f32 = 0.1;
const HTTP_DRAIN_FLOOR: std::time::Duration = std::time::Duration::from_millis(100);
const GRPC_CANCEL_RESERVE: std::time::Duration = std::time::Duration::from_millis(250);

#[derive(Clone)]
pub(crate) struct TransportState {
    pub(crate) http: SocketAddr,
    pub(crate) ws: Option<SocketAddr>,
    pub(crate) tcp: BTreeMap<String, SocketAddr>,
    pub(crate) udp: BTreeMap<String, SocketAddr>,
    pub(crate) management: Option<SocketAddr>,
}

pub(crate) struct TransportPlugin {
    after: Vec<PluginId>,
    pending: Option<PendingTransport>,
    runtime: Option<Arc<Runtime>>,
    router: Option<Router>,
    pub(super) tcp: Listeners<TcpService>,
    pub(super) udp: Listeners<UdpService>,
    http_addr: Option<SocketAddr>,
    ws_addr: Option<SocketAddr>,
    tcp_binds: Option<ListenerBinds>,
    udp_binds: Option<ListenerBinds>,
    management_addr: Option<SocketAddr>,
    pub(super) public_enabled: bool,
    security_registered: bool,
    trusted_proxy_unset: bool,
    pub(super) serve: HttpServeConfig,
    addresses: Option<TransportState>,
    pub(super) grpc: GrpcDrain,
}

impl TransportPlugin {
    pub(crate) fn from_app(
        app: &mut App,
        capabilities: kxed_core::ProcessCapabilities,
        after: Vec<PluginId>,
        security_registered: bool,
        serve: HttpServeConfig,
    ) -> Self {
        Self {
            after,
            pending: None,
            runtime: None,
            router: Some(std::mem::take(&mut app.router)),
            tcp: std::mem::take(&mut app.tcp),
            udp: std::mem::take(&mut app.udp),
            http_addr: app.http_addr,
            ws_addr: app.ws_addr,
            tcp_binds: app.tcp_binds.take(),
            udp_binds: app.udp_binds.take(),
            management_addr: app.management_addr,
            public_enabled: capabilities
                .contains(kxed_core::ProcessCapabilities::PUBLIC_CONNECTIONS),
            security_registered,
            trusted_proxy_unset: false,
            serve,
            addresses: None,
            grpc: GrpcDrain::default(),
        }
    }

    fn exposure(&self) -> exposure::ExposurePolicy {
        exposure::ExposurePolicy {
            http: self.http_addr,
            websocket: self.ws_addr,
            management_configured: self.management_addr.is_some(),
            security_registered: self.security_registered,
            allow_without_security: self.serve.allow_without_security,
            public_enabled: self.public_enabled,
            trusted_proxy_unset: self.trusted_proxy_unset,
        }
    }

    /// `App::check_config` 的公网暴露预检：输入按 `start` 的取法组装，判定与 `build` 是同一个函数。
    /// `registered` 与预检认领 section 用同一份，含 `declare_plugin` 声明的类型。
    pub(crate) fn check_configured_exposure(
        app: &App,
        config: &RuntimeConfigParts,
        registered: &[PluginId],
    ) -> PluginResult {
        let server = &config.server;
        let security_registered = security_registered(registered);
        // section 本身的错误已由 check_sections 列出，这里只看取值。
        let trusted_proxy_unset =
            security_registered && trusted_proxy_unset(&config.repository).unwrap_or(false);
        exposure::check_exposure(&exposure::ExposurePolicy {
            http: Some(app.http_addr.unwrap_or(server.http)),
            websocket: app.ws_addr.or(server.websocket),
            management_configured: app.management_addr.or(server.management).is_some(),
            security_registered,
            allow_without_security: server.serve.allow_without_security,
            public_enabled: config
                .fabric
                .capabilities
                .contains(kxed_core::ProcessCapabilities::PUBLIC_CONNECTIONS),
            trusted_proxy_unset,
        })
    }

    /// `App::check_config` 的路由与监听登记预检，判定与 `build` 是同一个函数。
    pub(crate) fn check_configured_registrations(
        app: &App,
        config: &RuntimeConfigParts,
    ) -> PluginResult {
        let public_enabled = public_enabled(config);
        check_registrations(Some(&app.router), &app.tcp, &app.udp, public_enabled)
    }

    /// `App::check_config` 的证书、私钥与静态挂载预检，与 `start` 是同一组函数，不绑定端口。
    pub(crate) fn check_configured_serve_files(
        app: &App,
        config: &RuntimeConfigParts,
    ) -> PluginResult {
        bind::check_serve_files(&app.router, &config.server.serve, public_enabled(config))
    }

    fn runtime(ctx: &impl RuntimeContext) -> PluginResult<Arc<Runtime>> {
        Ok(ctx.runtime_state()?.runtime.clone())
    }
}

fn public_enabled(config: &RuntimeConfigParts) -> bool {
    config
        .fabric
        .capabilities
        .contains(kxed_core::ProcessCapabilities::PUBLIC_CONNECTIONS)
}

fn check_registrations(
    router: Option<&Router>,
    tcp: &Listeners<TcpService>,
    udp: &Listeners<UdpService>,
    public_enabled: bool,
) -> PluginResult {
    if let Some(error) = router.and_then(|router| router.startup_errors.first()) {
        return Err(error.clone().into());
    }
    // `axum_router` 与 `map_axum` 交来的 graph 不经路径登记，保留路径只能在整张 graph 上判定。
    if router.is_some_and(|router| kxed_core::claims_reserved_http_path(&router.inner)) {
        return Err("route conflict: /healthz, /readyz, and /metrics are reserved by kxed".into());
    }
    tcp.check("tcp")?;
    udp.check("udp")?;
    // 每连接的读缓冲与 codec scratch 都按 max_frame_len 增长，且不占 outbound 字节预算；
    // 没有上界时每连接的未计量内存由应用自己声明的值决定。
    for listener in &tcp.entries {
        let max_frame_len = listener.service.max_frame_len;
        if public_enabled && !(1..=MAX_TCP_FRAME_LEN).contains(&max_frame_len) {
            return Err(format!(
                "TcpService::max_frame_len of App::tcp(\"{}\") must be within 1..={MAX_TCP_FRAME_LEN}",
                listener.name
            )
            .into());
        }
    }
    Ok(())
}

impl Plugin for TransportPlugin {
    fn declare(&self, dependencies: &mut PluginDeclaration) {
        dependencies.require::<MailboxPlugin>();
        for plugin in &self.after {
            dependencies.after_id(*plugin);
        }
    }

    fn build(&mut self, ctx: &mut PluginBuild) -> PluginResult {
        let repository = ctx.config_repository()?;
        self.trusted_proxy_unset = self.security_registered && trusted_proxy_unset(&repository)?;
        check_registrations(
            self.router.as_ref(),
            &self.tcp,
            &self.udp,
            self.public_enabled,
        )?;
        self.check_configured_names()?;
        exposure::check_exposure(&self.exposure())
    }

    async fn start(&mut self, ctx: PluginRun) -> PluginResult {
        let runtime = Self::runtime(&ctx)?;
        let routes = ctx.require_state::<WsRoutes>()?.seal()?;
        self.router
            .as_mut()
            .ok_or_else(|| PluginError::message("transport routes were already consumed"))?
            .ws
            .extend(routes.into_iter().map(WsRoute::from));
        crate::protocol::http::sse::register_metrics();
        crate::protocol::http::grpc_stream::register_metrics();
        let (addresses, pending) = self.prepare_servers(runtime.clone()).await?;
        self.addresses = Some(addresses.clone());
        ctx.provide(addresses)?;
        self.runtime = Some(runtime);
        self.pending = Some(pending);
        Ok(())
    }

    async fn ready(&mut self, ctx: PluginRun) -> PluginResult {
        let runtime = Self::runtime(&ctx)?;
        let mut pending = self
            .pending
            .take()
            .ok_or_else(|| PluginError::message("transport resources were not prepared"))?;
        if let Some(reload) = pending.tls.take_reload_task(ctx.stop_token()) {
            ctx.spawn("tls-reload", reload)?;
        }
        let pipeline = ctx.seal_http_pipeline()?;
        self.spawn_servers(pending, pipeline)?;
        if !transport_tasks_healthy(&runtime) {
            return Err("a transport task exited during startup".into());
        }
        ctx.spawn("supervisor", supervise(runtime.clone(), ctx.stop_token()))?;
        runtime.ready.store(true, Ordering::SeqCst);
        exposure::log_exposure(&self.exposure());
        if let Some(addresses) = &self.addresses {
            startup_log::log_ready(&runtime, addresses);
        }
        startup_log::hint_malloc_arenas();
        startup_log::warn_panic_abort();
        Ok(())
    }

    /// 停止接纳与关连接必须分开：其余 plugin 的 `begin_drain` 排在这里之后、任何 `drain`
    /// 之前，业务在那里给客户端发最后一帧，此刻连接必须还在。这里只关准入，关闭留给 `drain`。
    async fn begin_drain(&mut self, ctx: PluginStop) -> PluginResult {
        Self::runtime(&ctx)?.stop_admission();
        Ok(())
    }

    /// 在途 HTTP 请求的等待放在这里而不是 begin_drain：begin_drain 的单体上限只有
    /// 剩余窗口 25% 按 plugin 数均分，Transport 是 completion barrier，drain 不被它截断。
    /// 切片一开始就通知 SSE 与长轮询收尾：它们在 begin_drain 阶段还要转发业务的最后几帧。
    async fn drain(&mut self, ctx: PluginStop) -> PluginResult {
        let runtime = Self::runtime(&ctx)?;
        let slice = ctx.slice(HTTP_DRAIN_FRACTION, HTTP_DRAIN_FLOOR);
        let http_window = std::time::Instant::now() + slice;
        ctx.require_state::<kxed_core::HttpDrainSignal>()?
            .0
            .cancel();
        // 流式 gRPC 不会自己结束：留出一小段让 CANCELLED trailers 写出，连接就能在切片内正常关闭。
        let grpc_cutoff = http_window - (slice / 4).min(GRPC_CANCEL_RESERVE);
        runtime.settle_http_requests(grpc_cutoff).await;
        self.grpc.cancel();
        runtime.settle_http_requests(http_window).await;
        runtime.begin_shutdown();
        runtime.close_connections();
        runtime.stop_tasks(http_window, ctx.deadline()).await;
        Ok(())
    }

    async fn shutdown(&mut self, ctx: PluginStop) -> PluginResult {
        let runtime = Self::runtime(&ctx)?;
        self.pending.take();
        let errors = std::mem::take(&mut *runtime.task_errors.lock());
        self.runtime.take();
        if errors.is_empty() {
            Ok(())
        } else {
            Err(errors.join("; ").into())
        }
    }
}

#[cfg(feature = "security")]
fn trusted_proxy_unset(repository: &ConfigRepository) -> PluginResult<bool> {
    use crate::plugins::security::{SecurityConfig, TrustedProxyPolicy};
    let config = repository
        .section::<SecurityConfig>()
        .map_err(|error| PluginError::message(error.to_string()))?;
    Ok(config.trusted_proxy.policy == TrustedProxyPolicy::Unset)
}

#[cfg(not(feature = "security"))]
fn trusted_proxy_unset(_repository: &ConfigRepository) -> PluginResult<bool> {
    Ok(false)
}

#[cfg(feature = "security")]
pub(crate) fn security_registered(registered: &[PluginId]) -> bool {
    registered.contains(&PluginId::of::<crate::plugins::security::SecurityPlugin>())
}

#[cfg(not(feature = "security"))]
pub(crate) fn security_registered(_registered: &[PluginId]) -> bool {
    false
}

trait RuntimeContext {
    fn runtime_state(&self) -> PluginResult<Arc<RuntimeViewState>>;
}

macro_rules! runtime_context {
    ($context:ty) => {
        impl RuntimeContext for $context {
            fn runtime_state(&self) -> PluginResult<Arc<RuntimeViewState>> {
                self.require_state::<RuntimeViewState>()
            }
        }
    };
}

runtime_context!(PluginRun);
runtime_context!(PluginStop);

impl Drop for TransportPlugin {
    fn drop(&mut self) {
        self.pending.take();
        if let Some(runtime) = self.runtime.take() {
            runtime.emergency_stop();
        }
    }
}
