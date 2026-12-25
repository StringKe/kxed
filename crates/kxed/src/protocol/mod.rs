mod accept;
mod connection;
pub(crate) mod http;
mod linger;
mod methods;
mod read_timeout;
mod router;
#[cfg(test)]
pub(crate) mod support;
mod tcp;
pub(crate) mod tls;
mod udp;
mod write_timeout;
mod ws;

pub use methods::{
    IntoMethodRoute, MethodRoute, any, delete, get, head, on, options, patch, post, put,
};
#[cfg(any(feature = "static-files", feature = "fuzz"))]
pub(crate) use router::extract_request_host;
pub use router::{Grouped, ResourceRoutes, RouteGroup, Router, TopLevel};
pub(crate) use router::{HostDispatch, HostDispatchSlot, HttpMount, normalize_host_binding};
pub use tcp::{
    MAX_TCP_PAYLOAD, Tcp, TcpClient, TcpClientError, TcpClientOptions, TcpClientSession,
    TcpFrameCorrelator, TcpLateResponse, TcpReconnectPolicy, TcpService, TcpSessionWriter,
    TcpSubmitOutcome,
};
pub use udp::{
    MAX_UDP_PAYLOAD, Udp, UdpRpcClient, UdpRpcCodec, UdpRpcError, UdpRpcOptions, UdpService,
};
pub use ws::socket::{Conn, EventCx, FromConn, Msg, Route, Socket, Topic};
pub use ws::{Ws, WsExt, WsFrame};

pub(crate) use accept::{PEER_UNRESPONSIVE_TIMEOUT, render_listener_error_metrics};
pub(crate) use connection::render_protocol_metrics;
#[cfg(test)]
pub(crate) use connection::{new_connection, new_ws_connection};
pub(crate) use http::{track_http_requests, track_http_requests_with_body_limit};
pub(crate) use linger::render_linger_metrics;
#[cfg(test)]
pub(crate) use linger::{LINGER_TIME, cancelled_lingers};
pub(crate) use read_timeout::render_read_timeout_metrics;
pub(crate) use tcp::spawn_tcp_accept;
#[cfg(feature = "fuzz")]
pub(crate) use tcp::{LengthPrefix, TcpDecoder};
pub(crate) use udp::{spawn_udp_expirer, spawn_udp_receive, spawn_udp_writer};
pub(crate) use write_timeout::render_write_timeout_metrics;
#[cfg(feature = "fuzz")]
pub(crate) use ws::socket::fuzz_request as fuzz_channel_request;
pub(crate) use ws::{MAX_WEBSOCKET_PAYLOAD, mount_ws_routes};
#[cfg(feature = "fuzz")]
pub(crate) use ws::{derive_accept_key, is_websocket_upgrade, negotiate_deflate};
