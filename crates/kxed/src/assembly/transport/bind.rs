use super::TransportPlugin;
use super::conflicts::ListenerPlan;
use super::http_listeners::{bind_http_listeners, plan_http_listeners};
use super::sockets::{BoundSockets, BoundTcp, BoundUdp, bind_failed, listener_setting};
use crate::plugin::{PluginError, PluginResult};
use crate::protocol::http::bind as http_bind;
use crate::protocol::http::static_files;
use crate::protocol::tls::TlsAcceptors;
use crate::protocol::{HostDispatch, Router};
use crate::server::{HttpServeConfig, Runtime};
use kxed_core::ConfigRepository;
use kxed_core::http::Router as CoreRouter;
use std::collections::BTreeMap;
use std::net::SocketAddr;
use std::sync::Arc;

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

pub(super) type SitePolicyApplier =
    Box<dyn FnOnce(CoreRouter, Option<CoreRouter>) -> (CoreRouter, Option<CoreRouter>) + Send>;

pub(super) struct PreparedRoutes {
    pub(super) router: Router,
    pub(super) ws_host_dispatch: Option<HostDispatch>,
    pub(super) site_policy: Option<(SitePolicyApplier, SitePolicyApplier)>,
    pub(super) has_http_host_dispatch: bool,
}

pub(super) struct PendingTransport {
    pub(super) runtime: Arc<Runtime>,
    pub(super) routes: PreparedRoutes,
    pub(super) sockets: BoundSockets,
    pub(super) tls: TlsAcceptors,
}

impl TransportPlugin {
    pub(super) async fn prepare_servers(
        &mut self,
        runtime: Arc<Runtime>,
        repository: &ConfigRepository,
        extra_http: Option<&kxed_core::ExtraHttpListeners>,
        role: kxed_core::ProcessRole,
        mesh_addr: Option<SocketAddr>,
    ) -> PluginResult<(
        TransportState,
        PendingTransport,
        Option<HostDispatch>,
        kxed_web_site::AssetManifest,
    )> {
        let http_addr = self
            .http_addr
            .ok_or_else(|| PluginError::message("server.http.bind is unavailable"))?;
        // 证书、私钥与静态目录在绑定监听之前判定：失败时走 start rollback，不留下已绑定的端口。
        let tls = load_tls(&self.serve, self.public_enabled)?;
        let mut router = self
            .router
            .take()
            .ok_or_else(|| PluginError::message("transport routes were already consumed"))?;
        router.finish();
        let ws_addr = self.ws_addr.filter(|_| self.public_enabled);
        let has_ws = router.has_ws_routes(repository);
        let separate_ws = ws_addr.is_some() && has_ws;
        let (http_host_dispatch, ws_host_dispatch, site_policy) = router
            .prepare_host_transport(
                repository,
                runtime.clone(),
                self.public_enabled,
                separate_ws,
            )
            .map_err(PluginError::config)?;
        // 静态挂载与 SPA 回退在 pipeline 之前进入应用 graph，经过同一组 Security、trusted_hosts 与限流层。
        let (mounted_router, asset_manifest) = static_files::mount(
            router.inner,
            &self.serve.static_mounts,
            &self.serve.static_spas,
        )
        .map_err(PluginError::config)?;
        router.inner = mounted_router;
        let http_redirect_addr = self
            .serve
            .tls
            .as_ref()
            .filter(|_| self.public_enabled)
            .and_then(|tls| tls.http_redirect_bind);
        let planned_http = plan_http_listeners(
            &mut self.http_listeners,
            extra_http,
            &self.http_listener_binds,
            self.public_enabled,
            role,
            runtime.limits.http_max_in_flight_body_bytes,
        )?;
        let planned_http_addrs: Vec<(String, SocketAddr)> = planned_http
            .iter()
            .map(|item| (item.setting.clone(), item.addr))
            .collect();
        let mut inherited = super::systemd::take_inherited_listeners()?;
        let worker_mgmt_only = !self.public_enabled
            && (self.management_addr.is_some() || inherited.management.is_some())
            && inherited.http.is_none();
        if inherited.http.is_none() && inherited.management.is_none() {
            let planned_mesh =
                mesh_addr.or_else(|| super::conflicts::configured_mesh_bind(repository, role));
            self.listener_plan(
                (!worker_mgmt_only).then_some(http_addr),
                ws_addr.filter(|_| separate_ws),
                http_redirect_addr,
                planned_http_addrs,
                planned_mesh,
            )
            .check_distinct()?;
        }
        let http_bound = if worker_mgmt_only {
            None
        } else if let Some(pair) = inherited.http.take() {
            Some(pair)
        } else {
            Some(
                http_bind(http_addr)
                    .await
                    .map_err(bind_failed("server.http.bind".into(), http_addr))?,
            )
        };
        let http_redirect_listener = match http_redirect_addr {
            Some(addr) => {
                let failed = bind_failed("server.tls.http_redirect_bind".into(), addr);
                Some(http_bind(addr).await.map_err(failed)?)
            }
            None => None,
        };
        let ws_listener = if separate_ws {
            let target = ws_addr.expect("separate WebSocket address was checked");
            let failed = bind_failed("server.websocket.bind".into(), target);
            Some(http_bind(target).await.map_err(failed)?)
        } else {
            None
        };
        let http_listeners = bind_http_listeners(planned_http).await?;
        let tcp = self.bind_tcp().await?;
        let udp = self.bind_udp().await?;
        let management_listener = if let Some(pair) = inherited.management.take() {
            Some(pair)
        } else {
            match self.management_addr {
                Some(addr) => {
                    let failed = bind_failed("server.management.bind".into(), addr);
                    Some(http_bind(addr).await.map_err(failed)?)
                }
                None => None,
            }
        };
        let (http_listener, actual_http) = match http_bound {
            Some((listener, addr)) => (Some(listener), addr),
            None => (
                None,
                management_listener
                    .as_ref()
                    .map(|(_, addr)| *addr)
                    .unwrap_or(http_addr),
            ),
        };
        let addresses = TransportState {
            http: actual_http,
            http_listeners: http_listeners
                .iter()
                .map(|bound| (bound.name.clone(), bound.addr))
                .collect(),
            http_redirect: http_redirect_listener.as_ref().map(|(_, addr)| *addr),
            ws: ws_listener
                .as_ref()
                .map(|(_, addr)| *addr)
                .or((self.public_enabled && has_ws).then_some(actual_http)),
            tcp: tcp
                .iter()
                .map(|bound| (bound.name.clone(), bound.addr))
                .collect(),
            udp: udp
                .iter()
                .map(|bound| (bound.name.clone(), bound.addr))
                .collect(),
            management: management_listener.as_ref().map(|(_, addr)| *addr),
            mesh: mesh_addr,
        };
        Ok((
            addresses,
            PendingTransport {
                runtime,
                routes: PreparedRoutes {
                    router,
                    ws_host_dispatch,
                    site_policy,
                    has_http_host_dispatch: http_host_dispatch.is_some(),
                },
                sockets: BoundSockets {
                    http_listener,
                    http_port: actual_http.port(),
                    http_listeners,
                    http_redirect_listener,
                    ws_listener,
                    tcp,
                    udp,
                    management_listener,
                },
                tls,
            },
            http_host_dispatch,
            asset_manifest,
        ))
    }

    fn listener_plan(
        &self,
        http: Option<SocketAddr>,
        websocket: Option<SocketAddr>,
        http_redirect: Option<SocketAddr>,
        http_listeners: Vec<(String, SocketAddr)>,
        mesh: Option<SocketAddr>,
    ) -> ListenerPlan<'_> {
        let public = self.public_enabled;
        ListenerPlan {
            http,
            http_listeners,
            websocket,
            management: self.management_addr,
            mesh,
            http_redirect,
            tcp: self
                .tcp_binds
                .as_ref()
                .filter(|_| public)
                .map(|binds| (&self.tcp, binds)),
            udp: self
                .udp_binds
                .as_ref()
                .filter(|_| public)
                .map(|binds| (&self.udp, binds)),
        }
    }

    /// 公开连接关闭的进程不绑定任何业务 TCP/UDP 端口。
    async fn bind_tcp(&mut self) -> PluginResult<Vec<BoundTcp>> {
        let entries = std::mem::take(&mut self.tcp.entries);
        if !self.public_enabled || entries.is_empty() {
            return Ok(Vec::new());
        }
        let binds = self.tcp_binds.as_ref().ok_or("server.tcp is unavailable")?;
        let mut bound = Vec::with_capacity(entries.len());
        for entry in entries {
            let addr = binds.resolve(&entry.name, entry.service.bind);
            let explicit = entry.service.bind.is_some();
            let setting = listener_setting("tcp", &entry.name, explicit, binds);
            let listener = tokio::net::TcpListener::bind(addr)
                .await
                .map_err(bind_failed(setting.clone(), addr))?;
            let actual = listener.local_addr().map_err(bind_failed(setting, addr))?;
            bound.push(BoundTcp {
                name: entry.name,
                addr: actual,
                listener,
                service: entry.service,
            });
        }
        Ok(bound)
    }

    async fn bind_udp(&mut self) -> PluginResult<Vec<BoundUdp>> {
        let entries = std::mem::take(&mut self.udp.entries);
        if !self.public_enabled || entries.is_empty() {
            return Ok(Vec::new());
        }
        let binds = self.udp_binds.as_ref().ok_or("server.udp is unavailable")?;
        let mut bound = Vec::with_capacity(entries.len());
        for entry in entries {
            let addr = binds.resolve(&entry.name, entry.service.bind);
            let explicit = entry.service.bind.is_some();
            let setting = listener_setting("udp", &entry.name, explicit, binds);
            let socket = tokio::net::UdpSocket::bind(addr)
                .await
                .map_err(bind_failed(setting.clone(), addr))?;
            let actual = socket.local_addr().map_err(bind_failed(setting, addr))?;
            bound.push(BoundUdp {
                name: entry.name,
                addr: actual,
                socket,
                service: entry.service,
            });
        }
        Ok(bound)
    }

    pub(super) fn check_configured_names(&self) -> PluginResult {
        if let Some(binds) = &self.tcp_binds {
            self.tcp.check_configured("tcp", binds)?;
        }
        if let Some(binds) = &self.udp_binds {
            self.udp.check_configured("udp", binds)?;
        }
        Ok(())
    }
}

/// 公开连接关闭的进程只有运维 HTTP 面，与 management 一样保持明文，不加载证书。
/// 证书与私钥读不到或解析不了是配置错误：预检判 78，启动时同一类别。
fn load_tls(serve: &HttpServeConfig, public_enabled: bool) -> PluginResult<TlsAcceptors> {
    let settings = serve.tls.as_ref().filter(|_| public_enabled);
    TlsAcceptors::load(settings, serve.h2.is_some()).map_err(PluginError::config)
}

/// 预检与 start 用同一组函数判定证书、私钥与静态挂载，挂载结果与证书在预检里直接丢弃。
pub(super) fn check_serve_files(
    router: &Router,
    serve: &HttpServeConfig,
    public_enabled: bool,
) -> PluginResult {
    load_tls(serve, public_enabled)?;
    let _mounted = static_files::mount(
        router.inner.clone(),
        &serve.static_mounts,
        &serve.static_spas,
    )
    .map_err(PluginError::config)?;
    Ok(())
}
