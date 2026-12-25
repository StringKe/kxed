//! 已完成操作系统端口绑定的各类传输监听句柄集合。

use crate::protocol::{TcpService, UdpService};
use crate::server::ListenerBinds;
use kxed_core::http::Router as CoreRouter;
use std::net::SocketAddr;
use tokio::net::{TcpListener, UdpSocket};

pub(super) struct BoundSockets {
    pub(super) http_listener: Option<TcpListener>,
    pub(super) http_port: u16,
    pub(super) http_listeners: Vec<BoundHttpListener>,
    pub(super) http_redirect_listener: Option<(TcpListener, SocketAddr)>,
    pub(super) ws_listener: Option<(TcpListener, SocketAddr)>,
    pub(super) tcp: Vec<BoundTcp>,
    pub(super) udp: Vec<BoundUdp>,
    pub(super) management_listener: Option<(TcpListener, SocketAddr)>,
}

pub(super) struct BoundHttpListener {
    pub(super) name: String,
    pub(super) addr: SocketAddr,
    pub(super) listener: TcpListener,
    pub(super) router: CoreRouter,
    pub(super) max_body_bytes: Option<usize>,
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
pub(super) fn bind_failed(
    setting: String,
    addr: SocketAddr,
) -> impl FnOnce(std::io::Error) -> String {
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
