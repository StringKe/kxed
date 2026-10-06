use super::bind::PendingTransport;
use super::TransportPlugin;
use crate::protocol::http::{compression, ConnectionScope, ServeOptions};
use crate::protocol::tls::TlsHandshake;
use crate::runtime::CompressionSettings;
use crate::{
    health_router, http_serve, mount_ws_routes, spawn_tcp_accept, spawn_udp_expirer,
    spawn_udp_receive, spawn_udp_writer, track_http_requests, AxumRouter, DatagramSender,
    HttpListener, HttpState, PluginError, PluginResult, PublicHttpGraphs, Router, Runtime,
    RuntimeTask, SealedHttpPipeline, TcpService, UdpService,
};
use axum::http::StatusCode;
use axum::response::IntoResponse;
use kxed_core::{catch_route_conflict, claims_reserved_http_path};
use std::net::SocketAddr;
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
    pub(super) ws_listener: Option<(TcpListener, SocketAddr)>,
    pub(super) tcp: Vec<BoundTcp>,
    pub(super) udp: Vec<BoundUdp>,
    pub(super) management_listener: Option<(TcpListener, SocketAddr)>,
}

pub(super) struct BoundTcp {
    pub(super) name: String,
    pub(super) addr: SocketAddr,
    pub(super) listener: TcpListener,
    pub(super) service: TcpService,
}

pub(super) struct BoundUdp {
    pub(super) name: String,
    pub(super) addr: SocketAddr,
    pub(super) socket: UdpSocket,
    pub(super) service: UdpService,
}

impl TransportPlugin {
    pub(super) fn spawn_servers(
        &mut self,
        pending: PendingTransport,
        pipeline: SealedHttpPipeline,
    ) -> PluginResult {
        let PendingTransport {
            runtime,
            router,
            sockets,
            tls,
        } = pending;
        let BoundSockets {
            http_listener,
            ws_listener,
            tcp,
            udp,
            management_listener,
        } = sockets;
        let metrics_runtime = Arc::downgrade(&runtime);
        let readiness_runtime = Arc::downgrade(&runtime);
        let health = bound_operations(health_router(HttpState {
            readiness: Arc::new(move || match readiness_runtime.upgrade() {
                Some(runtime) => runtime.not_ready_reasons(),
                None => vec!["draining".into()],
            }),
            metrics: Arc::new(move || {
                metrics_runtime
                    .upgrade()
                    .map(|runtime| runtime.render_metrics())
                    .unwrap_or_default()
            }),
        }));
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
            self.serve.compression.as_ref(),
        )?;
        let public_router = track_http_requests(http_router, runtime.clone(), self.grpc.clone());
        let (public_router, public_kind) = if separate_mgmt && self.public_enabled {
            (
                isolate_operations_paths(public_router),
                HttpListener::Business,
            )
        } else {
            (public_router, HttpListener::BusinessWithProbes)
        };
        // 公网端口（含同端口的 WebSocket upgrade）按 ALPN 或 h2c 前言协商 HTTP/2；公开连接关闭时只是运维面，保持 HTTP/1。
        // drain 一开始就让公网连接收口：HTTP/2 发 GOAWAY，HTTP/1 不再 keep-alive，在途响应照常写完。
        let public_options = ServeOptions {
            tls: tls.http.clone(),
            h2: self.serve.h2.filter(|_| self.public_enabled),
            goaway: runtime
                .plugin_state
                .get::<kxed_core::HttpDrainSignal>()
                .map(|signal| signal.0.clone()),
        };
        spawn_http(
            &runtime,
            http_listener,
            public_router,
            public_kind,
            public_options,
        );
        if let Some((mgmt_listener, _)) = management_listener {
            let router = track_http_requests(health, runtime.clone(), self.grpc.clone());
            let options = ServeOptions::default();
            spawn_http(
                &runtime,
                mgmt_listener,
                router,
                HttpListener::Operations,
                options,
            );
        }
        if let Some((listener, _)) = ws_listener {
            let router = track_http_requests(
                separate_ws_router.expect("separate WebSocket router was built"),
                runtime.clone(),
                self.grpc.clone(),
            );
            // 独立 WebSocket 端口从不提供 operations 端点，但准入按路径分类：不挡住这三个路径，
            // 打向它的 GET /metrics 照样能吃掉 health 端口的 operations 预算。
            let router = isolate_operations_paths(router);
            let options = ServeOptions {
                tls: tls.websocket.clone(),
                ..ServeOptions::default()
            };
            spawn_http(&runtime, listener, router, HttpListener::Business, options);
        }
        for bound in tcp {
            spawn_tcp(&runtime, bound, tls.tcp.clone());
        }
        if !udp.is_empty() {
            for bound in udp {
                spawn_udp(&runtime, bound);
            }
            let expirer = spawn_udp_expirer(Arc::downgrade(&runtime));
            runtime.tasks.lock().push(RuntimeTask::Plain(expirer));
        }
        Ok(())
    }
}

fn spawn_tcp(runtime: &Arc<Runtime>, bound: BoundTcp, tls: Option<TlsHandshake>) {
    let accept = spawn_tcp_accept(bound.listener, bound.service, tls, runtime.clone());
    runtime.tasks.lock().push(RuntimeTask::Plain(accept));
}

fn spawn_udp(runtime: &Arc<Runtime>, bound: BoundUdp) {
    let socket = Arc::new(bound.socket);
    let (udp_out, udp_out_rx) = DatagramSender::channel(runtime.process_outbound_bytes.clone());
    let listener = runtime.register_udp_out(udp_out);
    let writer = spawn_udp_writer(socket.clone(), udp_out_rx);
    let receive = spawn_udp_receive(socket, listener, bound.service.handler, runtime.clone());
    let mut tasks = runtime.tasks.lock();
    tasks.push(RuntimeTask::UdpWriter(writer));
    tasks.push(RuntimeTask::UdpReceive(receive));
}

fn spawn_http(
    runtime: &Arc<Runtime>,
    listener: TcpListener,
    router: AxumRouter,
    kind: HttpListener,
    options: ServeOptions,
) {
    let scope = ConnectionScope {
        connections: runtime.http_connections.clone(),
        lingers: runtime.http_lingers.clone(),
        cancel: runtime.http_connection_cancel.clone(),
    };
    let limit = runtime.http_connection_limit(kind);
    let shutdown = runtime.shutdown_tx.subscribe();
    let served = http_serve(listener, router, shutdown, scope, limit, options);
    runtime.tasks.lock().push(RuntimeTask::Http(served));
}

/// management 端口分离时 operations 端点只由它提供。公网 listener 必须在准入之前就把三个保留
/// 路径挡掉，否则慢读的 GET /metrics 仍会耗尽与 management 共享的 operations 信号量，
/// 让 9090 上的 /readyz 直接 503，文档承诺的端口隔离形同虚设。
fn isolate_operations_paths(router: AxumRouter) -> AxumRouter {
    router.layer(axum::middleware::from_fn(
        |request: axum::extract::Request, next: axum::middleware::Next| async move {
            if matches!(request.uri().path(), "/healthz" | "/readyz" | "/metrics") {
                return StatusCode::NOT_FOUND.into_response();
            }
            next.run(request).await
        },
    ))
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
    compression: Option<&CompressionSettings>,
) -> PluginResult<(AxumRouter, Option<AxumRouter>)> {
    if claims_reserved_http_path(&router.inner) {
        return Err(PluginError::message(
            "route conflict: /healthz, /readyz, and /metrics are reserved by kxed",
        ));
    }
    let graph_panicked = |panic: String| {
        PluginError::message(format!(
            "public HTTP route graph construction panicked: {panic}"
        ))
    };
    let (user_router, separate) = catch_route_conflict(|| {
        let mut user_router = router.inner;
        if public_enabled && !separate_ws {
            user_router = mount_ws_routes(user_router, &router.ws, runtime.clone());
        }
        let separate =
            separate_ws.then(|| mount_ws_routes(AxumRouter::new(), &router.ws, runtime.clone()));
        pipeline
            .apply(PublicHttpGraphs::new(user_router, separate))
            .into_parts()
    })
    .map_err(graph_panicked)?;
    // 保留路径必须在 transform 之后的最终 graph 上再验一次：management 分离时 health 是空
    // router，merge 不再冲突，Plugin 的 http_transform 就能在公网端口占用 /metrics。
    if claims_reserved_http_path(&user_router) {
        return Err(PluginError::message(RESERVED_PATH_CLAIMED));
    }
    if !public_enabled {
        return Ok((health, None));
    }
    // 压缩只套在业务 graph 上，合并进来的 operations 端点不压缩。
    let user_router = compression::layer(user_router, compression);
    catch_route_conflict(|| (health.merge(user_router), separate)).map_err(graph_panicked)
}

const RESERVED_PATH_CLAIMED: &str =
    "a plugin transform claimed a reserved path: /healthz, /readyz, and /metrics are reserved by kxed";
