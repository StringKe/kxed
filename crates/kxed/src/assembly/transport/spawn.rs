use super::bind::{PendingTransport, PreparedRoutes};
use super::TransportPlugin;
use crate::outbound::datagram::DatagramSender;
use crate::plugin::{PluginError, PluginResult, PublicHttpGraphs, SealedHttpPipeline};
use crate::protocol::http::serve as http_serve;
use crate::protocol::http::{compression, health_router, ConnectionScope, HttpState, ServeOptions};
use crate::protocol::tls::TlsHandshake;
use crate::protocol::{
    mount_ws_routes, spawn_tcp_accept, spawn_udp_expirer, spawn_udp_receive, spawn_udp_writer,
    track_http_requests,
};
use crate::protocol::{TcpService, UdpService};
use crate::server::{HttpListener, Runtime, RuntimeTask};
use axum::http::StatusCode;
use axum::Router as AxumRouter;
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
    pub(super) http_listener: Option<TcpListener>,
    pub(super) http_port: u16,
    pub(super) http_redirect_listener: Option<(TcpListener, SocketAddr)>,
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
        trusted_hosts: Vec<String>,
    ) -> PluginResult {
        let PendingTransport {
            runtime,
            routes,
            sockets,
            tls,
        } = pending;
        let BoundSockets {
            http_listener,
            http_port,
            http_redirect_listener,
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
        let plugin_operations = plugin_management_routes(&runtime, separate_mgmt)?;
        // 公开连接关闭时 HTTP listener 本身就是 operations HTTP，此时即使另有管理端口也没有业务面需要隔离。
        let public_health = if separate_mgmt && self.public_enabled {
            AxumRouter::new()
        } else {
            health.clone()
        };
        let trailing_slash = routes.router.trailing_slash_policy();
        let (http_router, separate_ws_router) = self.merge_public_routes(
            public_health,
            routes,
            pipeline,
            runtime.clone(),
            separate_ws,
        )?;
        let public_kind = if separate_mgmt && self.public_enabled {
            HttpListener::Business
        } else {
            HttpListener::BusinessWithProbes
        };
        let public_router =
            track_http_requests(http_router, runtime.clone(), self.grpc.clone(), public_kind);
        // 公网端口（含同端口的 WebSocket upgrade）按 ALPN 或 h2c 前言协商 HTTP/2；公开连接关闭时只是运维面，保持 HTTP/1。
        // drain 启动即收拢公网连接：HTTP/2 发 GOAWAY，HTTP/1 关闭 keep-alive，在途响应照常写完。
        let public_options = ServeOptions {
            tls: tls.http.clone(),
            h2: self.serve.h2.filter(|_| self.public_enabled),
            goaway: runtime
                .plugin_state
                .get::<kxed_core::HttpDrainSignal>()
                .map(|signal| signal.0.clone()),
            trailing_slash,
        };
        if let Some(http_listener) = http_listener {
            spawn_http(
                &runtime,
                http_listener,
                public_router,
                public_kind,
                public_options,
            );
        }
        if let Some((redirect_listener, _)) = http_redirect_listener {
            #[cfg(any(feature = "tls", feature = "tls-ring"))]
            {
                let mut allowed = trusted_hosts;
                if let Some(tls_settings) = &self.serve.tls {
                    if let Some(acme) = &tls_settings.acme {
                        allowed.extend(acme.domains.iter().cloned());
                    }
                    for cert in &tls_settings.certs {
                        allowed.extend(cert.domains.iter().cloned());
                    }
                }
                let allowlist = crate::protocol::tls::RedirectHostAllowlist::from_entries(allowed);
                let router = bound_operations(crate::protocol::tls::redirect_router(
                    http_port,
                    tls.challenge_store(),
                    allowlist,
                ));
                let router = track_http_requests(
                    router,
                    runtime.clone(),
                    self.grpc.clone(),
                    HttpListener::Business,
                );
                spawn_http(
                    &runtime,
                    redirect_listener,
                    router,
                    HttpListener::Business,
                    ServeOptions::default(),
                );
            }
            #[cfg(not(any(feature = "tls", feature = "tls-ring")))]
            let _ = (redirect_listener, http_port, trusted_hosts);
        }
        if let Some((mgmt_listener, _)) = management_listener {
            let operations = super::super::node_stat::router(&runtime)?;
            let operations =
                catch_route_conflict(|| operations.merge(plugin_operations)).map_err(|panic| {
                    PluginError::message(format!("management routes conflict: {panic}"))
                })?;
            let router = track_http_requests(
                health.merge(bound_operations(operations)),
                runtime.clone(),
                self.grpc.clone(),
                HttpListener::Operations,
            );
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
            // 独立 WebSocket 端口从不提供 operations 端点，但准入按路径分类：不挡住这三个路径，打向它的 GET /metrics 照样能吃掉 health 端口的 operations 预算。
            let router = track_http_requests(
                separate_ws_router.expect("separate WebSocket router was built"),
                runtime.clone(),
                self.grpc.clone(),
                HttpListener::Business,
            );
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
                spawn_udp(&runtime, bound)?;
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

fn spawn_udp(runtime: &Arc<Runtime>, bound: BoundUdp) -> PluginResult {
    let socket = Arc::new(bound.socket);
    let (udp_out, udp_out_rx) = DatagramSender::channel(runtime.process_outbound_bytes.clone());
    let listener = runtime
        .register_udp_out(udp_out)
        .map_err(PluginError::message)?;
    let writer = spawn_udp_writer(socket.clone(), udp_out_rx);
    let receive = spawn_udp_receive(socket, listener, bound.service.handler, runtime.clone());
    let mut tasks = runtime.tasks.lock();
    tasks.push(RuntimeTask::UdpWriter(writer));
    tasks.push(RuntimeTask::UdpReceive(receive));
    Ok(())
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

/// plugin 经 `ManagementRoutes` 登记的端点只挂在分离的运维端口；没有运维端口时不挂到业务端口，写一条 warn 说明它们不可达。
fn plugin_management_routes(runtime: &Runtime, separate: bool) -> PluginResult<AxumRouter> {
    let Some(routes) = runtime.plugin_state.get::<kxed_core::ManagementRoutes>() else {
        return Ok(AxumRouter::new());
    };
    let (router, count) = routes.seal()?;
    if count > 0 && !separate {
        tracing::warn!(target: "kxed::runtime", count, "plugin management routes are not served because server.management.bind is not set; they are never mounted on the business port; set KXED__SERVER__MANAGEMENT__BIND=127.0.0.1:8081 to expose them");
    }
    Ok(router)
}

fn bound_operations(router: AxumRouter) -> AxumRouter {
    router
        .layer(TimeoutLayer::with_status_code(
            StatusCode::REQUEST_TIMEOUT,
            OPERATIONS_TIMEOUT,
        ))
        .layer(RequestBodyLimitLayer::new(OPERATIONS_BODY_LIMIT))
}

impl TransportPlugin {
    fn merge_public_routes(
        &self,
        health: AxumRouter,
        routes: PreparedRoutes,
        pipeline: SealedHttpPipeline,
        runtime: Arc<Runtime>,
        separate_ws: bool,
    ) -> PluginResult<(AxumRouter, Option<AxumRouter>)> {
        let PreparedRoutes {
            mut router,
            ws_host_dispatch,
            site_policy,
            has_http_host_dispatch,
        } = routes;
        let error_formatters = std::mem::take(&mut router.error_formatters);
        let graph_panicked = |panic: String| {
            PluginError::message(format!(
                "public HTTP route graph construction panicked: {panic}"
            ))
        };
        let has_error_pages = pipeline.has_error_pages();
        let public_spa_fallback = !self.serve.static_spas.is_empty() && !has_http_host_dispatch;
        let (user_router, separate) = catch_route_conflict(|| {
            let mut user_router = router.inner;
            if self.public_enabled && !separate_ws {
                user_router = mount_ws_routes(user_router, &router.ws, runtime.clone());
            }
            let separate = separate_ws.then(|| {
                let ws_router = mount_ws_routes(AxumRouter::new(), &router.ws, runtime.clone());
                match ws_host_dispatch {
                    Some(dispatch) => dispatch.wrap(ws_router),
                    None => ws_router,
                }
            });
            let graphs = PublicHttpGraphs::new(user_router, separate);
            let applied = if public_spa_fallback {
                pipeline.apply_with_public_fallback(graphs)
            } else {
                pipeline.apply(graphs)
            };
            applied.into_parts()
        })
        .map_err(graph_panicked)?;
        // 保留路径必须在 transform 之后的最终 graph 上单独校验：management 分离时公网侧 health 为空路由，不会在 merge 时触发路由冲突，需显式拦截占用 `/metrics` 等保留路径的 `http_transform`。
        if claims_reserved_http_path(&user_router) {
            return Err(PluginError::message(RESERVED_PATH_CLAIMED));
        }
        if !self.public_enabled {
            return Ok((health, None));
        }
        let (user_router, separate) = match site_policy {
            Some(apply) => apply(user_router, separate),
            None => (user_router, separate),
        };
        let (user_router, separate) =
            crate::protocol::http::maintenance::guard(&runtime.plugin_state, user_router, separate);
        let user_router =
            crate::protocol::Router::apply_error_formatters(user_router, error_formatters);
        let user_router = if has_error_pages {
            user_router
        } else {
            crate::protocol::http::error_page::layer(user_router)
        };
        // 压缩只套在业务 graph 上，合并进来的 operations 端点不压缩。
        let user_router = compression::layer(user_router, self.serve.compression.as_ref());
        catch_route_conflict(|| (health.merge(user_router), separate)).map_err(graph_panicked)
    }
}

const RESERVED_PATH_CLAIMED: &str =
    "a plugin transform claimed a reserved path: /healthz, /readyz, and /metrics are reserved by kxed";
