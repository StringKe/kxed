use super::TransportPlugin;
use crate::{
    health_router, http_serve, mount_ws_routes, reserved_path_guard, spawn_tcp_accept,
    spawn_udp_expirer, spawn_udp_receive, spawn_udp_writer, track_http_requests, AxumRouter,
    DatagramSender, HttpState, PluginError, PluginResult, PublicHttpGraphs, Router, Runtime,
    RuntimeTask, SealedHttpPipeline,
};
use axum::http::StatusCode;
use std::net::SocketAddr;
use std::panic::{catch_unwind, AssertUnwindSafe};
use std::sync::Arc;
use std::time::Duration;
use tokio::net::{TcpListener, UdpSocket};
use tower_http::limit::RequestBodyLimitLayer;
use tower_http::timeout::TimeoutLayer;

/// ops endpoint 不进 sealed HTTP pipeline，官方 Security transform 的 body limit 与 timeout 对它们不生效；
/// framework 用固定上限补齐同一类有界保护，同时保持它们不被业务 Session/Auth/Authz 拦截。
const OPERATIONS_BODY_LIMIT: usize = 4_096;
const OPERATIONS_TIMEOUT: Duration = Duration::from_secs(5);

pub(super) struct BoundSockets {
    pub(super) http_listener: TcpListener,
    pub(super) actual_http: SocketAddr,
    pub(super) ws_listener: Option<(TcpListener, SocketAddr)>,
    pub(super) tcp_listener: Option<(TcpListener, SocketAddr)>,
    pub(super) udp_socket: Option<(UdpSocket, SocketAddr)>,
    pub(super) management_listener: Option<(TcpListener, SocketAddr)>,
}

impl TransportPlugin {
    pub(super) fn spawn_servers(
        &mut self,
        runtime: Arc<Runtime>,
        router: Router,
        sockets: BoundSockets,
        pipeline: SealedHttpPipeline,
    ) -> PluginResult {
        let BoundSockets {
            http_listener,
            actual_http,
            ws_listener,
            tcp_listener,
            udp_socket,
            management_listener,
        } = sockets;
        let metrics_runtime = Arc::downgrade(&runtime);
        let readiness_runtime = Arc::downgrade(&runtime);
        let health = bound_operations(health_router(HttpState {
            readiness: Arc::new(move || {
                readiness_runtime
                    .upgrade()
                    .is_some_and(|runtime| runtime.is_ready())
            }),
            metrics: Arc::new(move || {
                metrics_runtime
                    .upgrade()
                    .map(|runtime| runtime.render_metrics())
                    .unwrap_or_default()
            }),
        }));
        let has_ws = !router.ws.is_empty();
        let separate_ws = ws_listener.is_some();
        let separate_mgmt = management_listener.is_some();
        // 公开连接关闭时 HTTP listener 本身就是 operations HTTP，此时即使另有管理端口也没有业务面需要隔离。
        let public_health = if separate_mgmt && self.public_enabled {
            AxumRouter::new()
        } else {
            health.clone()
        };
        let (http_router, separate_ws_router) = merge_public_routes(
            public_health,
            router,
            pipeline,
            runtime.clone(),
            separate_ws,
            self.public_enabled,
        )?;
        self.spawn_http(
            runtime.clone(),
            http_listener,
            track_http_requests(http_router, runtime.clone()),
        );
        if let Some((mgmt_listener, _)) = management_listener {
            let router = track_http_requests(health, runtime.clone());
            self.spawn_management(runtime.clone(), mgmt_listener, router);
        }
        self.spawn_websocket(
            runtime.clone(),
            actual_http,
            separate_ws_router,
            ws_listener,
            has_ws,
        );
        self.spawn_tcp(runtime.clone(), tcp_listener);
        self.spawn_udp(runtime, udp_socket);
        Ok(())
    }

    fn spawn_http(&self, runtime: Arc<Runtime>, listener: TcpListener, router: AxumRouter) {
        runtime.tasks.lock().push(RuntimeTask::Http(http_serve(
            listener,
            router,
            runtime.shutdown_tx.subscribe(),
            runtime.ready.clone(),
        )));
    }

    fn spawn_management(&self, runtime: Arc<Runtime>, listener: TcpListener, router: AxumRouter) {
        runtime.tasks.lock().push(RuntimeTask::Http(http_serve(
            listener,
            router,
            runtime.shutdown_tx.subscribe(),
            runtime.ready.clone(),
        )));
    }

    fn spawn_websocket(
        &self,
        runtime: Arc<Runtime>,
        actual_http: SocketAddr,
        router: Option<AxumRouter>,
        listener: Option<(TcpListener, SocketAddr)>,
        has_routes: bool,
    ) -> Option<SocketAddr> {
        if let Some((listener, addr)) = listener {
            let router = track_http_requests(
                router.expect("separate WebSocket router was built"),
                runtime.clone(),
            );
            self.spawn_http(runtime, listener, router);
            Some(addr)
        } else if self.public_enabled && has_routes {
            Some(actual_http)
        } else {
            None
        }
    }

    fn spawn_tcp(
        &mut self,
        runtime: Arc<Runtime>,
        listener: Option<(TcpListener, SocketAddr)>,
    ) -> Option<SocketAddr> {
        let (listener, addr) = listener?;
        let max_frame_len = self.tcp_framer.max_frame_len();
        runtime
            .tasks
            .lock()
            .push(RuntimeTask::Plain(spawn_tcp_accept(
                listener,
                self.tcp.take(),
                self.tcp_framer.clone(),
                self.tcp_default_framer,
                max_frame_len,
                runtime.clone(),
            )));
        Some(addr)
    }

    fn spawn_udp(
        &mut self,
        runtime: Arc<Runtime>,
        socket: Option<(UdpSocket, SocketAddr)>,
    ) -> Option<SocketAddr> {
        let (socket, addr) = socket?;
        let socket = Arc::new(socket);
        let (udp_out, udp_out_rx) = DatagramSender::channel(runtime.process_outbound_bytes.clone());
        runtime.udp_out.store(Some(Arc::new(udp_out)));
        runtime
            .tasks
            .lock()
            .push(RuntimeTask::UdpWriter(spawn_udp_writer(
                socket.clone(),
                udp_out_rx,
            )));
        runtime
            .tasks
            .lock()
            .push(RuntimeTask::Plain(spawn_udp_receive(
                socket,
                self.udp.take(),
                runtime.clone(),
            )));
        runtime
            .tasks
            .lock()
            .push(RuntimeTask::Plain(spawn_udp_expirer(Arc::downgrade(
                &runtime,
            ))));
        Some(addr)
    }
}

fn bound_operations(router: AxumRouter) -> AxumRouter {
    router
        .layer(TimeoutLayer::with_status_code(
            StatusCode::REQUEST_TIMEOUT,
            OPERATIONS_TIMEOUT,
        ))
        .layer(RequestBodyLimitLayer::new(OPERATIONS_BODY_LIMIT))
}

fn merge_public_routes(
    health: AxumRouter,
    router: Router,
    pipeline: SealedHttpPipeline,
    runtime: Arc<Runtime>,
    separate_ws: bool,
    public_enabled: bool,
) -> PluginResult<(AxumRouter, Option<AxumRouter>)> {
    let quiet = QuietPanics::install();
    let reserved = catch_unwind(AssertUnwindSafe(|| {
        drop(reserved_path_guard().merge(router.inner.clone()));
    }));
    let route_graphs = reserved.is_ok().then(|| {
        catch_unwind(AssertUnwindSafe(|| {
            let mut user_router = router.inner;
            if public_enabled && !separate_ws {
                user_router = mount_ws_routes(user_router, &router.ws, runtime.clone());
            }
            let separate = separate_ws
                .then(|| mount_ws_routes(AxumRouter::new(), &router.ws, runtime.clone()));
            let graphs = pipeline.apply(PublicHttpGraphs::new(user_router, separate));
            let (user_router, separate) = graphs.into_parts();
            if public_enabled {
                (health.merge(user_router), separate)
            } else {
                (health, None)
            }
        }))
    });
    drop(quiet);
    match route_graphs {
        Some(Ok(graphs)) => Ok(graphs),
        Some(Err(_)) => Err(PluginError::message(
            "public HTTP route graph construction panicked: duplicate route path or invalid layer",
        )),
        None => Err(PluginError::message(
            "route conflict: /healthz, /readyz, and /metrics are reserved by kxed",
        )),
    }
}

type PanicHook = Box<dyn Fn(&std::panic::PanicHookInfo<'_>) + Sync + Send>;

/// 冲突探测用 panic 做信号，但进程级 hook 是全局的：只静音本线程，其他线程的 panic message 与 backtrace 照常输出。
struct QuietPanics {
    previous: Arc<PanicHook>,
}

impl QuietPanics {
    fn install() -> Self {
        let previous = Arc::new(std::panic::take_hook());
        let forwarded = previous.clone();
        let quiet = std::thread::current().id();
        std::panic::set_hook(Box::new(move |info| {
            if std::thread::current().id() != quiet {
                forwarded(info);
            }
        }));
        Self { previous }
    }
}

impl Drop for QuietPanics {
    fn drop(&mut self) {
        // 先丢弃静音 hook 才能独占 Arc，从而原样装回上一个 hook 而不是每次 App 启动都多包一层。
        drop(std::panic::take_hook());
        let previous = std::mem::replace(&mut self.previous, Arc::new(Box::new(|_| {})));
        match Arc::try_unwrap(previous) {
            Ok(hook) => std::panic::set_hook(hook),
            Err(shared) => std::panic::set_hook(Box::new(move |info| shared(info))),
        }
    }
}
