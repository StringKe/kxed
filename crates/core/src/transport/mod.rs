//! transport 合同：连接写入面 SPI、WebSocket handler 类型与 plugin WebSocket 路由表。

mod connection;
mod departure;
mod handler_panic;
mod reserved;
mod routes;
mod ws;

pub use connection::ConnectionSink;
pub use departure::peer_departed_io;
pub use handler_panic::{
    catch_handler_panic, catch_handler_panic_sync, install_handler_panic_hook,
    take_handler_panic_location, within_handler, within_handler_future, CaughtPanic,
};
pub(crate) use reserved::panic_message;
pub use reserved::{catch_route_conflict, claims_reserved_http_path};
pub use routes::{
    is_reserved_http_path, WsGetFn, WsHandlerFn, WsRoute, WsRoutes, RESERVED_HTTP_PATHS,
};
pub use ws::{ReadPumpExit, Ws, WsFrame};
