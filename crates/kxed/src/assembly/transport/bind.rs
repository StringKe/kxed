use super::conflicts::ListenerPlan;
use super::spawn::{BoundSockets, BoundTcp, BoundUdp};
use super::{TransportPlugin, TransportState};
use crate::plugin::{PluginError, PluginResult};
use crate::protocol::http::bind as http_bind;
use crate::protocol::http::static_files;
use crate::protocol::tls::TlsAcceptors;
use crate::protocol::{mount_ws_routes, HostDispatch, Router};
use crate::runtime::{HttpServeConfig, ListenerBinds, Runtime};
use axum::Router as AxumRouter;
use kxed_core::ConfigRepository;
use std::net::SocketAddr;
use std::sync::Arc;

pub(super) struct PendingTransport {
    pub(super) runtime: Arc<Runtime>,
    pub(super) router: Router,
    pub(super) ws_host_dispatch: Option<HostDispatch>,
    pub(super) sockets: BoundSockets,
    pub(super) tls: TlsAcceptors,
}

impl TransportPlugin {
    pub(super) async fn prepare_servers(
        &mut self,
        runtime: Arc<Runtime>,
        repository: &ConfigRepository,
    ) -> PluginResult<(TransportState, PendingTransport, Option<HostDispatch>)> {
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
        let resolved_hosts = router
            .take_resolved_hosts(repository)
            .map_err(PluginError::config)?;
        // 静态挂载在 pipeline 之前进入应用 graph，与普通路由经过同一组 Security、Auth 层。
        router.inner = static_files::mount(router.inner, &self.serve.static_mounts)
            .map_err(PluginError::config)?;
        let ws_addr = self.ws_addr.filter(|_| self.public_enabled);
        let has_ws = !router.ws.is_empty() || resolved_hosts.iter().any(|tree| !tree.ws.is_empty());
        let separate_ws = ws_addr.is_some() && has_ws;
        let (http_host_dispatch, ws_host_dispatch) = if self.public_enabled
            && !resolved_hosts.is_empty()
        {
            let mut http_trees = Vec::with_capacity(resolved_hosts.len());
            let mut ws_trees = Vec::new();
            for tree in resolved_hosts {
                if separate_ws {
                    let ws_router = mount_ws_routes(AxumRouter::new(), &tree.ws, runtime.clone());
                    ws_trees.push((tree.host.clone(), ws_router));
                    http_trees.push((tree.host, tree.inner));
                } else {
                    let http_router = if tree.ws.is_empty() {
                        tree.inner
                    } else {
                        mount_ws_routes(tree.inner, &tree.ws, runtime.clone())
                    };
                    http_trees.push((tree.host, http_router));
                }
            }
            (
                HostDispatch::from_routers(http_trees),
                separate_ws
                    .then(|| HostDispatch::from_routers(ws_trees))
                    .flatten(),
            )
        } else {
            (None, None)
        };
        self.listener_plan(http_addr, ws_addr.filter(|_| separate_ws))
            .check_distinct()?;
        let (http_listener, actual_http) = http_bind(http_addr)
            .await
            .map_err(bind_failed("server.http.bind".into(), http_addr))?;
        let ws_listener = if separate_ws {
            let target = ws_addr.expect("separate WebSocket address was checked");
            let failed = bind_failed("server.websocket.bind".into(), target);
            Some(http_bind(target).await.map_err(failed)?)
        } else {
            None
        };
        let tcp = self.bind_tcp().await?;
        let udp = self.bind_udp().await?;
        let management_listener = match self.management_addr {
            Some(addr) => {
                let failed = bind_failed("server.management.bind".into(), addr);
                Some(http_bind(addr).await.map_err(failed)?)
            }
            None => None,
        };
        let addresses = TransportState {
            http: actual_http,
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
        };
        Ok((
            addresses,
            PendingTransport {
                runtime,
                router,
                ws_host_dispatch,
                sockets: BoundSockets {
                    http_listener,
                    ws_listener,
                    tcp,
                    udp,
                    management_listener,
                },
                tls,
            },
            http_host_dispatch,
        ))
    }

    fn listener_plan(&self, http: SocketAddr, websocket: Option<SocketAddr>) -> ListenerPlan<'_> {
        let public = self.public_enabled;
        ListenerPlan {
            http,
            websocket,
            management: self.management_addr,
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
    let _mounted = static_files::mount(router.inner.clone(), &serve.static_mounts)
        .map_err(PluginError::config)?;
    Ok(())
}

/// 绑定失败时指出地址来自哪一处：服务上的显式地址、具名配置或协议默认地址。
pub(super) fn listener_setting(
    protocol: &str,
    name: &str,
    explicit: bool,
    binds: &ListenerBinds,
) -> String {
    if explicit {
        format!("App::{protocol}(\"{name}\") explicit bind")
    } else if binds.named.contains_key(name) {
        format!("server.{protocol}.listeners.{name}.bind")
    } else {
        format!("server.{protocol}.bind for App::{protocol}(\"{name}\")")
    }
}

/// 多个 listener 一起绑定，只有 os error 的消息分不出是哪个端口冲突；对常见绑定失败补充具体改法。
fn bind_failed(setting: String, addr: SocketAddr) -> impl FnOnce(std::io::Error) -> String {
    move |error| {
        let hint = match error.kind() {
            std::io::ErrorKind::AddrInUse => format!(
                "; stop the process using port {}, or change {setting} to another port (use port 0 in tests)",
                addr.port()
            ),
            std::io::ErrorKind::PermissionDenied if addr.port() < 1024 => {
                "; ports below 1024 require elevated privileges (bind a port >= 1024 or grant CAP_NET_BIND_SERVICE)".to_owned()
            }
            std::io::ErrorKind::AddrNotAvailable => {
                "; that IP is not assigned on this host (use 127.0.0.1 for local dev or 0.0.0.0 for all interfaces)".to_owned()
            }
            _ => String::new(),
        };
        format!("{setting} {addr} cannot be bound: {error}{hint}")
    }
}
