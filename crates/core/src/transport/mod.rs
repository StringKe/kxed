//! transport 合同：连接写入面 SPI、WebSocket handler 类型与 plugin WebSocket 路由表。

mod connection;
mod routes;
mod ws;

pub use connection::ConnectionSink;
pub use routes::{
    is_reserved_http_path, WsGetFn, WsHandlerFn, WsRoute, WsRoutes, RESERVED_HTTP_PATHS,
};
pub use ws::{Ws, WsFrame};
