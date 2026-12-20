mod bind;
mod conflicts;
mod context;
mod exposure;
mod http_listeners;
mod registrations;
mod sockets;
mod spawn;
pub(crate) mod startup_log;
mod supervisor;
pub(crate) mod systemd;
pub(crate) use systemd::has_inherited_management_fd;

use super::MailboxPlugin;
use crate::app::Listeners;
use crate::plugin::{Plugin, PluginBuild, PluginDeclaration, PluginResult, PluginRun, PluginStop};
use crate::plugin::{PluginError, PluginId};
use crate::protocol::http::grpc_stream::GrpcDrain;
use crate::protocol::MAX_TCP_PAYLOAD;
use crate::protocol::{Router, TcpService, UdpService};
use crate::server::{
    HttpListenerConfig, HttpServeConfig, ListenerBinds, Runtime, RuntimeConfigParts, WsRoute,
};
use crate::App;
use bind::PendingTransport;
pub(crate) use context::security_registered;
use context::{implicit_environment, trusted_proxy_unset, RuntimeContext};
use kxed_core::WsRoutes;
use registrations::{check_registrations, check_routes_and_listeners};
use std::collections::BTreeMap;
use std::net::SocketAddr;
use std::sync::{atomic::Ordering, Arc};
use supervisor::{supervise, transport_tasks_healthy};

/// 每连接的 TCP 读缓冲与自定义 codec 的 scratch buffer 都按 `max_frame_len` 增长，且都不计入 outbound 字节预算；上界让「连接数 x 每连接内存」有确定的上限。
pub const MAX_TCP_FRAME_LEN: usize = 4 * MAX_TCP_PAYLOAD;

const GRPC_CANCEL_RESERVE: std::time::Duration = std::time::Duration::from_millis(250);

#[derive(Clone)]
pub(crate) struct TransportState {
    pub(crate) http: SocketAddr,
    pub(crate) http_listeners: BTreeMap<String, SocketAddr>,
    pub(crate) http_redirect: Option<SocketAddr>,
    pub(crate) ws: Option<SocketAddr>,
    pub(crate) tcp: BTreeMap<String, SocketAddr>,
    pub(crate) udp: BTreeMap<String, SocketAddr>,
    pub(crate) management: Option<SocketAddr>,
    pub(crate) mesh: Option<SocketAddr>,
}

pub(crate) struct TransportPlugin {
    after: Vec<PluginId>,
    pending: Option<PendingTransport>,
    runtime: Option<Arc<Runtime>>,
    router: Option<Router>,
    pub(super) http_listeners: Listeners<kxed_core::HttpListenerService>,
    pub(super) tcp: Listeners<TcpService>,
    pub(super) udp: Listeners<UdpService>,
    http_addr: Option<SocketAddr>,
    pub(super) http_listener_binds: BTreeMap<String, HttpListenerConfig>,
    ws_addr: Option<SocketAddr>,
    tcp_binds: Option<ListenerBinds>,
    udp_binds: Option<ListenerBinds>,
    management_addr: Option<SocketAddr>,
    pub(super) public_enabled: bool,
    security_registered: bool,
    trusted_proxy_unset: bool,
    implicit_environment: Option<String>,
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
            http_listeners: std::mem::take(&mut app.http_listeners),
            tcp: std::mem::take(&mut app.tcp),
            udp: std::mem::take(&mut app.udp),
            http_addr: app.http_addr,
            http_listener_binds: std::mem::take(&mut app.http_listener_binds),
            ws_addr: app.ws_addr,
            tcp_binds: app.tcp_binds.take(),
            udp_binds: app.udp_binds.take(),
            management_addr: app.management_addr,
            public_enabled: capabilities
                .contains(kxed_core::ProcessCapabilities::PUBLIC_CONNECTIONS),
            security_registered,
            trusted_proxy_unset: false,
            implicit_environment: None,
            serve,
            addresses: None,
            grpc: GrpcDrain::default(),
        }
    }

    fn exposure(&self) -> exposure::ExposurePolicy {
        exposure::ExposurePolicy {
            http: self.http_addr,
            websocket: self.ws_addr,
            management: self.management_addr,
            security_registered: self.security_registered,
            allow_without_security: self.serve.allow_without_security,
            public_enabled: self.public_enabled,
            trusted_proxy_unset: self.trusted_proxy_unset,
            implicit_environment: self.implicit_environment.clone(),
            release_build: !cfg!(debug_assertions),
        }
    }

    /// `App::check_config` 的公网暴露预检：输入按 `start` 的取法组装，判定与 `build` 是同一个函数。
    /// `registered` 是 start 实际注册的条目，含 `declare_plugin` 声明的类型，不含 embedded。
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
            management: app.management_addr.or(server.management),
            security_registered,
            allow_without_security: server.serve.allow_without_security,
            public_enabled: config
                .fabric
                .capabilities
                .contains(kxed_core::ProcessCapabilities::PUBLIC_CONNECTIONS),
            trusted_proxy_unset,
            implicit_environment: implicit_environment(&config.repository),
            release_build: !cfg!(debug_assertions),
        })
    }

    /// `App::check_config` 的路由与监听登记预检，判定与 `build` 是同一个函数。
    pub(crate) fn check_configured_registrations(
        app: &App,
        config: &RuntimeConfigParts,
    ) -> PluginResult {
        check_routes_and_listeners(
            Some(&app.router),
            &config.repository,
            &app.http_listeners,
            &app.tcp,
            &app.udp,
            public_enabled(config),
        )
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
        self.implicit_environment = implicit_environment(&repository);
        check_registrations(
            self.router.as_ref(),
            &repository,
            &self.http_listeners,
            &self.tcp,
            &self.udp,
            self.public_enabled,
        )?;
        self.check_configured_names()?;
        exposure::check_exposure(&self.exposure())
    }

    async fn start(&mut self, ctx: PluginRun) -> PluginResult {
        let runtime = Self::runtime(&ctx)?;
        let repository = ctx.config_repository()?;
        let routes = ctx.require_state::<WsRoutes>()?.seal()?;
        self.router
            .as_mut()
            .ok_or_else(|| PluginError::message("transport routes were already consumed"))?
            .ws
            .extend(routes.into_iter().map(WsRoute::from));
        crate::protocol::http::grpc_stream::register_metrics();
        let extra_http = ctx.app_state().get::<kxed_core::ExtraHttpListeners>();
        #[cfg(feature = "mesh")]
        let mesh_addr = ctx
            .app_state()
            .get::<kxed_plugins::mesh::MeshBoundAddr>()
            .map(|bound| bound.0);
        #[cfg(not(feature = "mesh"))]
        let mesh_addr: Option<SocketAddr> = None;
        let role = ctx.process_role();
        let (addresses, pending, host_dispatch, asset_manifest) = self
            .prepare_servers(
                runtime.clone(),
                &repository,
                extra_http.as_deref(),
                role,
                mesh_addr,
            )
            .await?;
        if !asset_manifest.is_empty()
            && ctx
                .app_state()
                .get::<kxed_web_site::AssetManifest>()
                .is_none()
        {
            ctx.provide(asset_manifest)?;
        }
        ctx.require_state::<crate::protocol::HostDispatchSlot>()?
            .set(host_dispatch);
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
        if let Some(acme) = pending.tls.take_acme_task(ctx.stop_token()) {
            ctx.spawn("tls-acme", acme)?;
        }
        let pipeline = ctx.seal_http_pipeline()?;
        #[cfg(feature = "security")]
        let trusted_hosts = ctx
            .config_repository()
            .ok()
            .and_then(|repo| {
                repo.config::<crate::plugins::security::SecurityConfig>()
                    .ok()
            })
            .map(|cfg| cfg.trusted_hosts.clone())
            .unwrap_or_default();
        #[cfg(not(feature = "security"))]
        let trusted_hosts: Vec<String> = Vec::new();
        self.spawn_servers(pending, pipeline, trusted_hosts)?;
        if !transport_tasks_healthy(&runtime) {
            return Err("a transport task exited during startup".into());
        }
        ctx.spawn("supervisor", supervise(runtime.clone(), ctx.stop_token()))?;
        runtime.ready.store(true, Ordering::SeqCst);
        exposure::log_exposure(&self.exposure());
        let http_tls = self.serve.tls.as_ref().is_some_and(|t| t.listeners.http);
        if let Some(addresses) = &self.addresses {
            startup_log::log_ready(&runtime, addresses, http_tls);
        }
        if let Ok(repository) = ctx.config_repository() {
            startup_log::warn_plaintext_secure_cookies(&repository, &self.after, http_tls);
        }
        startup_log::hint_malloc_arenas();
        startup_log::warn_panic_abort();
        Ok(())
    }

    /// 停止接纳与关连接必须分开：其余 plugin 的 `begin_drain` 排在这里之后、任何 `drain` 之前，业务在那里给客户端发最后一帧，此刻连接必须还在。这里只关准入，关闭留给 `drain`。
    async fn begin_drain(&mut self, ctx: PluginStop) -> PluginResult {
        Self::runtime(&ctx)?.stop_admission();
        Ok(())
    }

    /// 在途 HTTP 请求的等待放在这里而不是 begin_drain：begin_drain 的单体上限只有剩余窗口 25% 按 plugin 数均分，Transport 是 completion barrier，drain 不被它截断。
    /// 窗口来自 `server.shutdown`，卡住的 handler 或不结束的 SSE 吃不掉后面实体 deactivate 的预算。
    async fn drain(&mut self, ctx: PluginStop) -> PluginResult {
        let runtime = Self::runtime(&ctx)?;
        let budget = runtime.limits.shutdown;
        let start = std::time::Instant::now();
        let remaining = ctx.remaining();
        // 为取消连接后的收尾与 socket/permit 归还预留余量，避免 http_window 顶到 deadline 误判为 Expired。
        let settle_reserve = std::time::Duration::from_millis(500).min(remaining / 4);
        let usable = remaining.saturating_sub(settle_reserve);
        let http = budget.http_drain.min(usable);
        let http_window = start + http;
        let connection_window = start + budget.connection_drain.min(usable);
        ctx.require_state::<kxed_core::HttpDrainSignal>()?
            .0
            .cancel();
        // 先触发停机信号并等全部 HTTP accept 循环退出、释放监听套接字，停止接受新连接后再排空在途请求与已建连接。
        runtime.begin_shutdown();
        runtime.stop_http_accept_loops(ctx.deadline()).await;
        // 流式 gRPC 不会自己结束：留出一小段让 CANCELLED trailers 写出，连接就能在窗口内正常关闭。
        let grpc_cutoff = http_window - (http / 4).min(GRPC_CANCEL_RESERVE);
        runtime.settle_http_requests(grpc_cutoff).await;
        self.grpc.cancel();
        runtime.settle_http_requests(http_window).await;
        runtime.settle_connections(connection_window).await;
        runtime.close_connections();
        runtime
            .stop_tasks(http_window, connection_window, ctx.deadline())
            .await;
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

impl Drop for TransportPlugin {
    fn drop(&mut self) {
        self.pending.take();
        if let Some(runtime) = self.runtime.take() {
            runtime.emergency_stop();
        }
    }
}
