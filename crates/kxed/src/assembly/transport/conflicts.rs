//! 同一进程的两个监听落在同一协议、IP 与端口上时，start 要到第二次 bind 才失败；
//! 预检与 start 绑定之前用同一判定提前报出是哪两处配置相撞。

use super::http_listeners::planned_app_http_listeners;
use super::sockets::listener_setting;
use super::{TransportPlugin, public_enabled};
use crate::App;
use crate::app::Listeners;
use crate::app::cli::builtin::separate_ws;
use crate::plugin::{PluginError, PluginResult};
use crate::protocol::{TcpService, UdpService};
use crate::server::{ListenerBinds, RuntimeConfigParts};
use std::net::SocketAddr;

impl TransportPlugin {
    /// `App::check_config` 的监听地址去重，与 `start` 绑定前是同一判定；WebSocket 是否单独绑定与 `about`、`routes` 同一判定。
    pub(crate) fn check_configured_listeners(
        app: &App,
        config: &RuntimeConfigParts,
    ) -> PluginResult {
        let server = &config.server;
        let public = public_enabled(config);
        let http_listeners = planned_app_http_listeners(
            &app.http_listeners,
            &server.http_listeners,
            public,
            server.role,
            server.limits.http_max_in_flight_body_bytes,
        )?;
        let management = app.management_addr.or(server.management);
        let worker_mgmt_only = !public && management.is_some();
        ListenerPlan {
            http: (!worker_mgmt_only).then_some(app.http_addr.unwrap_or(server.http)),
            http_listeners,
            websocket: separate_ws(app, &config.repository, server.websocket, public),
            management,
            mesh: configured_mesh_bind(&config.repository, server.role),
            http_redirect: public
                .then(|| {
                    server
                        .serve
                        .tls
                        .as_ref()
                        .and_then(|tls| tls.http_redirect_bind)
                })
                .flatten(),
            tcp: public.then_some((&app.tcp, &server.tcp)),
            udp: public.then_some((&app.udp, &server.udp)),
        }
        .check_distinct()
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum Protocol {
    Tcp,
    Udp,
}

#[derive(Debug)]
struct Planned {
    setting: String,
    protocol: Protocol,
    addr: SocketAddr,
}

/// 独立私网 Mesh 监听配置地址：未启用、未配置或 `worker` 角色未开启 `listen_in_worker` 时为 `None`。
#[cfg(feature = "mesh")]
pub(super) fn configured_mesh_bind(
    repository: &kxed_core::ConfigRepository,
    role: kxed_core::ProcessRole,
) -> Option<SocketAddr> {
    let cfg = repository.config::<kxed_plugins::mesh::MeshConfig>().ok()?;
    if !cfg.enabled {
        return None;
    }
    if role == kxed_core::ProcessRole::Worker && !cfg.listen_in_worker {
        return None;
    }
    cfg.parsed_bind().ok().flatten()
}

#[cfg(not(feature = "mesh"))]
pub(super) fn configured_mesh_bind(
    _repository: &kxed_core::ConfigRepository,
    _role: kxed_core::ProcessRole,
) -> Option<SocketAddr> {
    None
}

/// 本进程会绑定的全部监听；`websocket` 只在单独绑定时传入，`named` 为 `None` 表示不绑定业务 TCP、UDP。
pub(super) struct ListenerPlan<'a> {
    pub(super) http: Option<SocketAddr>,
    pub(super) http_listeners: Vec<(String, SocketAddr)>,
    pub(super) websocket: Option<SocketAddr>,
    pub(super) management: Option<SocketAddr>,
    pub(super) mesh: Option<SocketAddr>,
    pub(super) http_redirect: Option<SocketAddr>,
    pub(super) tcp: Option<(&'a Listeners<TcpService>, &'a ListenerBinds)>,
    pub(super) udp: Option<(&'a Listeners<UdpService>, &'a ListenerBinds)>,
}

impl ListenerPlan<'_> {
    /// 端口 0 由系统分配，不会相撞；地址按字面比较，`0.0.0.0` 与具体 IP 能否共存随平台而定，不在这里判定。
    pub(super) fn check_distinct(&self) -> PluginResult {
        let planned = self.planned();
        for (index, later) in planned.iter().enumerate() {
            if later.addr.port() == 0 {
                continue;
            }
            let clash = planned[..index]
                .iter()
                .find(|earlier| earlier.protocol == later.protocol && earlier.addr == later.addr);
            if let Some(earlier) = clash {
                let protocol = match later.protocol {
                    Protocol::Tcp => "TCP",
                    Protocol::Udp => "UDP",
                };
                return Err(PluginError::config(format!(
                    "{} and {} both bind {protocol} {}; give one of them another address or port",
                    earlier.setting, later.setting, later.addr
                )));
            }
        }
        Ok(())
    }

    fn planned(&self) -> Vec<Planned> {
        let tcp = |setting: &str, addr| Planned {
            setting: setting.to_owned(),
            protocol: Protocol::Tcp,
            addr,
        };
        let mut planned: Vec<Planned> = self
            .http
            .into_iter()
            .map(|addr| tcp("server.http.bind", addr))
            .collect();
        planned.extend(
            self.http_listeners
                .iter()
                .map(|(setting, addr)| tcp(setting, *addr)),
        );
        planned.extend(
            self.websocket
                .map(|addr| tcp("server.websocket.bind", addr)),
        );
        if let Some((listeners, binds)) = self.tcp {
            planned.extend(listeners.entries.iter().map(|entry| Planned {
                setting: listener_setting("tcp", &entry.name, entry.service.bind.is_some(), binds),
                protocol: Protocol::Tcp,
                addr: binds.resolve(&entry.name, entry.service.bind),
            }));
        }
        if let Some((listeners, binds)) = self.udp {
            planned.extend(listeners.entries.iter().map(|entry| Planned {
                setting: listener_setting("udp", &entry.name, entry.service.bind.is_some(), binds),
                protocol: Protocol::Udp,
                addr: binds.resolve(&entry.name, entry.service.bind),
            }));
        }
        planned.extend(
            self.management
                .map(|addr| tcp("server.management.bind", addr)),
        );
        planned.extend(self.mesh.map(|addr| tcp("mesh.bind", addr)));
        planned.extend(
            self.http_redirect
                .map(|addr| tcp("server.tls.http_redirect_bind", addr)),
        );
        planned
    }
}

#[cfg(test)]
mod tests {
    use super::ListenerPlan;
    use crate::AppErr;
    use crate::app::Listeners;
    use crate::protocol::{Tcp, TcpService, Udp, UdpService};
    use crate::server::ListenerBinds;
    use std::collections::BTreeMap;
    use std::net::SocketAddr;
    use std::panic::Location;

    async fn noop_tcp(_: Tcp) -> Result<(), AppErr> {
        Ok(())
    }

    async fn noop_udp(_: Udp) -> Result<(), AppErr> {
        Ok(())
    }

    fn addr(text: &str) -> SocketAddr {
        text.parse().unwrap()
    }

    fn binds(default: &str) -> ListenerBinds {
        ListenerBinds {
            default: addr(default),
            named: BTreeMap::new(),
        }
    }

    fn plan<'a>(http: &str, management: Option<&str>) -> ListenerPlan<'a> {
        ListenerPlan {
            http: Some(addr(http)),
            http_listeners: Vec::new(),
            websocket: None,
            management: management.map(addr),
            mesh: None,
            http_redirect: None,
            tcp: None,
            udp: None,
        }
    }

    #[test]
    fn http_and_mesh_on_one_port_are_rejected() {
        let mut listeners = plan("0.0.0.0:28002", Some("127.0.0.1:28001"));
        listeners.mesh = Some(addr("0.0.0.0:28002"));
        let error = listeners.check_distinct().unwrap_err().to_string();
        assert!(
            error.contains("server.http.bind and mesh.bind both bind TCP 0.0.0.0:28002"),
            "{error}"
        );
        listeners.mesh = Some(addr("0.0.0.0:28003"));
        assert!(listeners.check_distinct().is_ok());
    }

    #[test]
    fn http_and_management_on_one_port_are_rejected() {
        let error = plan("0.0.0.0:8080", Some("0.0.0.0:8080"))
            .check_distinct()
            .unwrap_err()
            .to_string();
        assert!(
            error
                .contains("server.http.bind and server.management.bind both bind TCP 0.0.0.0:8080"),
            "{error}"
        );
        assert!(
            plan("0.0.0.0:8080", Some("0.0.0.0:9090"))
                .check_distinct()
                .is_ok()
        );
        assert!(
            plan("127.0.0.1:0", Some("127.0.0.1:0"))
                .check_distinct()
                .is_ok()
        );
    }

    #[test]
    fn named_listeners_sharing_the_default_address_are_rejected() {
        let tcp_binds = binds("127.0.0.1:9443");
        let udp_binds = binds("127.0.0.1:9443");
        let mut tcp = Listeners::<TcpService>::default();
        for name in ["game", "chat"] {
            tcp.push(
                name.to_owned(),
                TcpService::new(noop_tcp),
                Location::caller(),
            );
        }
        let mut udp = Listeners::<UdpService>::default();
        udp.push(
            "probe".to_owned(),
            UdpService::new(noop_udp),
            Location::caller(),
        );
        let mut listeners = plan("127.0.0.1:8080", None);
        listeners.udp = Some((&udp, &udp_binds));
        assert!(
            listeners.check_distinct().is_ok(),
            "TCP and UDP may share a port"
        );
        listeners.tcp = Some((&tcp, &tcp_binds));
        let error = listeners.check_distinct().unwrap_err().to_string();
        assert!(error.contains("App::tcp(\"chat\")"), "{error}");
        assert!(error.contains("both bind TCP 127.0.0.1:9443"), "{error}");
    }
}
