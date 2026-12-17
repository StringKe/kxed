//! 已完成操作系统端口绑定的各类传输监听句柄集合。

use crate::protocol::{TcpService, UdpService};
use axum::Router as AxumRouter;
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
    pub(super) router: AxumRouter,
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
