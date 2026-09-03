use super::TransportPlugin;
use crate::{
    health_router, http_serve, mount_ws_routes, reserved_path_guard, spawn_tcp_accept,
    spawn_udp_expirer, spawn_udp_receive, spawn_udp_writer, track_http_requests, AxumRouter,
    DatagramSender, HttpState, PluginError, PluginResult, PublicHttpGraphs, Router, Runtime,
    RuntimeTask, SealedHttpPipeline,
};
use std::net::SocketAddr;
use std::panic::{catch_unwind, AssertUnwindSafe};
use std::sync::Arc;
use tokio::net::{TcpListener, UdpSocket};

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
        let health = health_router(HttpState {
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
        });
        let has_ws = !router.ws.is_empty();
        let separate_ws = ws_listener.is_some();
        let separate_mgmt = management_listener.is_some();
        let public_health = if separate_mgmt {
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
            self.spawn_management(runtime.clone(), mgmt_listener, health);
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

fn merge_public_routes(
    health: AxumRouter,
    router: Router,
    pipeline: SealedHttpPipeline,
    runtime: Arc<Runtime>,
    separate_ws: bool,
    public_enabled: bool,
) -> PluginResult<(AxumRouter, Option<AxumRouter>)> {
    let hook = std::panic::take_hook();
    std::panic::set_hook(Box::new(|_| {}));
    let route_graphs = catch_unwind(AssertUnwindSafe(|| {
        drop(reserved_path_guard().merge(router.inner.clone()));
        let mut user_router = router.inner;
        if public_enabled && !separate_ws {
            user_router = mount_ws_routes(user_router, &router.ws, runtime.clone());
        }
        let separate =
            separate_ws.then(|| mount_ws_routes(AxumRouter::new(), &router.ws, runtime.clone()));
        let graphs = pipeline.apply(PublicHttpGraphs::new(user_router, separate));
        let (user_router, separate) = graphs.into_parts();
        if public_enabled {
            (health.merge(user_router), separate)
        } else {
            (health, None)
        }
    }));
    std::panic::set_hook(hook);
    route_graphs.map_err(|_| {
        PluginError::message("route conflict: /healthz, /readyz, and /metrics are reserved by kxed")
    })
}
