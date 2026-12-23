//! transport 合同：连接写入面 SPI、WebSocket handler 类型与 plugin WebSocket 路由表。

mod connection;
mod departure;
mod handler_panic;
mod http_listeners;
mod management;
mod matched_route;
mod read_deadline;
mod reserved;
mod routes;
pub(crate) mod slow_poll;
mod ws;

/// HTTP transport 进入 drain 时取消。SSE、long-poll 这类长响应在 handler 里 select 它，主动结束响应，而不是等 drain 切片到期后被强制取消。
#[derive(Clone, Debug, Default)]
pub struct HttpDrainSignal(pub tokio_util::sync::CancellationToken);

impl HttpDrainSignal {
    pub fn is_draining(&self) -> bool {
        self.0.is_cancelled()
    }

    pub async fn draining(&self) {
        self.0.cancelled().await;
    }
}

pub use connection::ConnectionSink;
pub use departure::is_peer_departure;
pub use handler_panic::{
    catch_handler_panic, catch_handler_panic_sync, install_handler_panic_hook,
    take_handler_panic_location, within_handler, within_handler_future, CaughtPanic,
};
pub use http_listeners::{
    ExtraHttpListeners, HttpListenerBindPolicy, HttpListenerService, RegisteredHttpListener,
};
pub use management::ManagementRoutes;
pub use matched_route::{report_matched_route, MatchedRouteSlot};
pub use read_deadline::{read_before_deadline, READ_DEADLINE_RECHECK};
pub(crate) use reserved::panic_message;
pub use reserved::{catch_route_conflict, claims_reserved_http_path};
pub use routes::{
    is_reserved_http_path, WsGetFn, WsHandlerFn, WsRoute, WsRoutes, RESERVED_HTTP_PATHS,
};
pub use ws::{
    is_message_too_big, ChannelParams, CloseReason, ConnectionControl, ConnectionId, ReadPumpExit,
    SharedConnectionControl, Ws, WsFrame,
};
