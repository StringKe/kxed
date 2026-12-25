//! `kxed` 自有 HTTP 层公共骨架：统一消息体、提取器、响应系统、路由器、中间件、SSE、WebSocket 与单段 Range 解析。

pub mod body;
pub mod extract;
pub mod handler;
pub mod middleware;
pub mod range;
pub mod response;
pub mod router;
pub mod sse;
pub mod ws;

pub use ::bytes::Bytes;
pub use ::http::{
    Extensions, HeaderMap, HeaderName, HeaderValue, Method, StatusCode, Uri, Version, header,
    request, uri,
};
pub use body::{
    Body, BodyDataStream, BodyLimit, BodyLimitError, BodyLimitLayer, BoxError, ConnectInfo,
    DEFAULT_BODY_LIMIT, MatchedPath, OriginalUri, Request, Response, to_bytes,
};
pub use router::{
    MethodFilter, MethodRoute, Router, any, connect, delete, get, head, on, options, patch, post,
    put, trace,
};
