//! `fuzz/` 的入口：只转调 facade 私有的入站请求头解析，不变式由 fuzz target 断言。

use axum::http::HeaderMap;
use std::sync::Arc;

/// 入站 `x-request-id`：接受时原样沿用。
pub fn request_id(headers: &HeaderMap) -> Option<Arc<str>> {
    crate::protocol::http::inbound_request_id(headers)
}

/// W3C `traceparent`：返回 trace id 与 parent id。
pub fn trace_parent(headers: &HeaderMap) -> Option<([u8; 16], [u8; 8])> {
    crate::protocol::http::trace_parent(headers).map(|trace| (trace.trace_id, trace.parent_id))
}
