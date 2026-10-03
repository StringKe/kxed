mod exposure;
mod spawn;
mod startup_log;
mod supervisor;

use super::{MailboxPlugin, RuntimeViewState};
use crate::plugin::{
    Plugin, PluginBuild, PluginDependencies, PluginDrain, PluginFuture, PluginReady, PluginResult,
    PluginShutdown, PluginStart,
};
use crate::{
    http_bind, App, PluginError, PluginId, Router, Runtime, TcpFn, TcpFramer, UdpFn, WsRoute,
    WsRoutes, MAX_TCP_PAYLOAD,
};
use spawn::BoundSockets;
use std::net::SocketAddr;
use std::sync::atomic::Ordering;
use std::sync::Arc;
use supervisor::{supervise, transport_tasks_healthy};

/// 每连接的 TCP 读缓冲与自定义 framer 的 scratch buffer 都按 `max_frame_len` 增长，
/// 且都不计入 outbound 字节预算；上界让「连接数 x 每连接内存」有确定的上限。
pub const MAX_TCP_FRAME_LEN: usize = 4 * MAX_TCP_PAYLOAD;

/// 在途 HTTP 请求与已建 HTTP 连接的 graceful 等待共用总窗口切出的一小段，
/// 卡住的 handler 或不结束的 SSE 吃不掉后面实体 deactivate 的预算。
const HTTP_DRAIN_FRACTION: f32 = 0.1;
const HTTP_DRAIN_FLOOR: std::time::Duration = std::time::Duration::from_millis(100);

#[derive(Clone)]
pub(crate) struct TransportState {
    pub(crate) http: SocketAddr,
    pub(crate) ws: Option<SocketAddr>,
    pub(crate) tcp: Option<SocketAddr>,
    pub(crate) udp: Option<SocketAddr>,
    pub(crate) management: Option<SocketAddr>,
}

pub(crate) struct TransportPlugin {
    after: Vec<PluginId>,
    pending: Option<PendingTransport>,
    runtime: Option<Arc<Runtime>>,
    router: Option<Router>,
    pub(super) tcp: Option<TcpFn>,
    pub(super) tcp_framer: Arc<dyn TcpFramer>,
    pub(super) tcp_default_framer: bool,
    pub(super) udp: Option<UdpFn>,
    http_addr: Option<SocketAddr>,
    ws_addr: Option<SocketAddr>,
    tcp_addr: Option<SocketAddr>,
    udp_addr: Option<SocketAddr>,
    management_addr: Option<SocketAddr>,
    pub(super) public_enabled: bool,
    security_registered: bool,
    addresses: Option<TransportState>,
}

impl TransportPlugin {
    pub(crate) fn from_app(
        app: &mut App,
        capabilities: kxed_core::ProcessCapabilities,
        after: Vec<PluginId>,
        security_registered: bool,
    ) -> Self {
        Self {
            after,
            pending: None,
            runtime: None,
            router: Some(std::mem::take(&mut app.router)),
            tcp: app.tcp.take(),
            tcp_framer: app.tcp_framer.clone(),
            tcp_default_framer: app.tcp_default_framer,
            udp: app.udp.take(),
            http_addr: app.http_addr,
            ws_addr: app.ws_addr,
            tcp_addr: app.tcp_addr,
            udp_addr: app.udp_addr,
            management_addr: app.management_addr,
            public_enabled: capabilities
                .contains(kxed_core::ProcessCapabilities::PUBLIC_CONNECTIONS),
            security_registered,
            addresses: None,
        }
    }

    fn runtime(ctx: &impl RuntimeContext) -> PluginResult<Arc<Runtime>> {
        Ok(ctx.runtime_state()?.runtime.clone())
    }
}

impl Plugin for TransportPlugin {
    fn dependencies(&self, dependencies: &mut PluginDependencies) {
        dependencies.require::<MailboxPlugin>();
        for plugin in &self.after {
            dependencies.after_id(*plugin);
        }
    }

    fn build(&mut self, _ctx: &mut PluginBuild) -> PluginResult {
        if let Some(error) = self
            .router
            .as_ref()
            .and_then(|router| router.startup_errors.first())
        {
            return Err(error.clone().into());
        }
        // 每连接的读缓冲与 framer scratch 都按 max_frame_len 增长，且不占 outbound 字节预算；
        // 没有上界时每连接的未计量内存由应用自己声明的值决定。
        if self.public_enabled
            && !(1..=MAX_TCP_FRAME_LEN).contains(&self.tcp_framer.max_frame_len())
        {
            return Err(
                format!("TcpFramer::max_frame_len must be within 1..={MAX_TCP_FRAME_LEN}").into(),
            );
        }
        Ok(())
    }

    fn start<'a>(&'a mut self, ctx: PluginStart) -> PluginFuture<'a> {
        Box::pin(async move {
            let runtime = Self::runtime(&ctx)?;
            let routes = ctx.require_state::<WsRoutes>()?.seal()?;
            self.router
                .as_mut()
                .ok_or_else(|| PluginError::message("transport routes were already consumed"))?
                .ws
                .extend(routes.into_iter().map(WsRoute::from));
            let (addresses, pending) = self.prepare_servers(runtime.clone()).await?;
            self.addresses = Some(addresses.clone());
            ctx.provide(addresses)?;
            self.runtime = Some(runtime);
            self.pending = Some(pending);
            Ok(())
        })
    }

    fn ready<'a>(&'a mut self, ctx: PluginReady) -> PluginFuture<'a> {
        Box::pin(async move {
            let runtime = Self::runtime(&ctx)?;
            let pending = self
                .pending
                .take()
                .ok_or_else(|| PluginError::message("transport resources were not prepared"))?;
            let pipeline = ctx.seal_http_pipeline()?;
            self.spawn_servers(pending.runtime, pending.router, pending.sockets, pipeline)?;
            if !transport_tasks_healthy(&runtime) {
                return Err("a transport task exited during startup".into());
            }
            ctx.spawn("supervisor", supervise(runtime.clone(), ctx.stop_token()))?;
            runtime.ready.store(true, Ordering::SeqCst);
            if let Some(addresses) = &self.addresses {
                exposure::warn_exposed(addresses, self.public_enabled, self.security_registered);
                startup_log::log_ready(&runtime, addresses);
            }
            startup_log::hint_malloc_arenas();
            startup_log::warn_panic_abort();
            Ok(())
        })
    }

    /// 停止接纳与关连接必须分开：其余 plugin 的 `begin_drain` 排在这里之后、任何 `drain`
    /// 之前，业务在那里给客户端发最后一帧，此刻连接必须还在。这里只关准入，关闭留给 `drain`。
    fn begin_drain<'a>(&'a mut self, ctx: PluginDrain) -> PluginFuture<'a> {
        Box::pin(async move {
            Self::runtime(&ctx)?.stop_admission();
            Ok(())
        })
    }

    /// 在途 HTTP 请求的等待放在这里而不是 begin_drain：begin_drain 的单体上限只有
    /// 剩余窗口 25% 按 plugin 数均分，Transport 是 completion barrier，drain 不被它截断。
    fn drain<'a>(&'a mut self, ctx: PluginDrain) -> PluginFuture<'a> {
        Box::pin(async move {
            let runtime = Self::runtime(&ctx)?;
            let http_window =
                std::time::Instant::now() + ctx.slice(HTTP_DRAIN_FRACTION, HTTP_DRAIN_FLOOR);
            runtime.settle_http_requests(http_window).await;
            runtime.begin_shutdown();
            runtime.close_connections();
            runtime.stop_tasks(http_window, ctx.deadline()).await;
            Ok(())
        })
    }

    fn shutdown<'a>(&'a mut self, ctx: PluginShutdown) -> PluginFuture<'a> {
        Box::pin(async move {
            let runtime = Self::runtime(&ctx)?;
            self.pending.take();
            let errors = std::mem::take(&mut *runtime.task_errors.lock());
            self.runtime.take();
            if errors.is_empty() {
                Ok(())
            } else {
                Err(errors.join("; ").into())
            }
        })
    }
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

runtime_context!(PluginStart);
runtime_context!(PluginReady);
runtime_context!(PluginDrain);
runtime_context!(PluginShutdown);

impl TransportPlugin {
    async fn prepare_servers(
        &mut self,
        runtime: Arc<Runtime>,
    ) -> PluginResult<(TransportState, PendingTransport)> {
        let http_addr = self
            .http_addr
            .ok_or_else(|| PluginError::message("server.http.bind is unavailable"))?;
        let (ws_addr, tcp_addr, udp_addr) = self.public_addresses()?;
        let (http_listener, actual_http) = http_bind(http_addr)
            .await
            .map_err(bind_failed("server.http.bind", http_addr))?;
        let router = self
            .router
            .take()
            .ok_or_else(|| PluginError::message("transport routes were already consumed"))?;
        let separate_ws = self.public_enabled && ws_addr.is_some() && !router.ws.is_empty();
        let ws_listener = if separate_ws {
            let target = ws_addr.expect("separate WebSocket address was checked");
            let failed = bind_failed("server.websocket.bind", target);
            Some(http_bind(target).await.map_err(failed)?)
        } else {
            None
        };
        let tcp_listener = match tcp_addr {
            Some(addr) => {
                let listener = tokio::net::TcpListener::bind(addr)
                    .await
                    .map_err(bind_failed("server.tcp.bind", addr))?;
                let actual = listener
                    .local_addr()
                    .map_err(bind_failed("server.tcp.bind", addr))?;
                Some((listener, actual))
            }
            None => None,
        };
        let udp_socket = match udp_addr {
            Some(addr) => {
                let socket = tokio::net::UdpSocket::bind(addr)
                    .await
                    .map_err(bind_failed("server.udp.bind", addr))?;
                let actual = socket
                    .local_addr()
                    .map_err(bind_failed("server.udp.bind", addr))?;
                Some((socket, actual))
            }
            None => None,
        };
        let management_listener = match self.management_addr {
            Some(addr) => {
                let failed = bind_failed("server.management.bind", addr);
                Some(http_bind(addr).await.map_err(failed)?)
            }
            None => None,
        };
        let addresses = TransportState {
            http: actual_http,
            ws: ws_listener
                .as_ref()
                .map(|(_, addr)| *addr)
                .or((self.public_enabled && !router.ws.is_empty()).then_some(actual_http)),
            tcp: tcp_listener.as_ref().map(|(_, addr)| *addr),
            udp: udp_socket.as_ref().map(|(_, addr)| *addr),
            management: management_listener.as_ref().map(|(_, addr)| *addr),
        };
        Ok((
            addresses,
            PendingTransport {
                runtime,
                router,
                sockets: BoundSockets {
                    http_listener,
                    actual_http,
                    ws_listener,
                    tcp_listener,
                    udp_socket,
                    management_listener,
                },
            },
        ))
    }

    fn public_addresses(
        &self,
    ) -> PluginResult<(Option<SocketAddr>, Option<SocketAddr>, Option<SocketAddr>)> {
        if !self.public_enabled {
            return Ok((None, None, None));
        }
        // 没有注册 handler 的协议不占端口：空 listener 只会接受连接再立即丢弃。
        Ok((
            self.ws_addr,
            self.tcp_addr.filter(|_| self.tcp.is_some()),
            self.udp_addr.filter(|_| self.udp.is_some()),
        ))
    }
}

/// 多个 listener 一起绑定，只有 os error 的消息分不出是哪个端口冲突。
fn bind_failed(setting: &'static str, addr: SocketAddr) -> impl FnOnce(std::io::Error) -> String {
    move |error| format!("{setting} {addr} cannot be bound: {error}")
}

struct PendingTransport {
    runtime: Arc<Runtime>,
    router: Router,
    sockets: BoundSockets,
}

impl Drop for TransportPlugin {
    fn drop(&mut self) {
        self.pending.take();
        if let Some(runtime) = self.runtime.take() {
            runtime.emergency_stop();
        }
    }
}
