//! `fuzz/` 的入口：只转调 facade 私有的入站请求头解析与 dispatch 信封解码，不变式由 fuzz target 断言。

use axum::http::HeaderMap;
use bytes::{Bytes, BytesMut};
use std::sync::Arc;

/// 业务 TCP 默认分帧 `u32le payload_length | payload` 的解码：每次至多切出一帧，`Ok(None)` 表示需要更多字节。
pub fn tcp_frame(buffer: &mut BytesMut) -> Result<Option<Bytes>, crate::AppErr> {
    use crate::protocol::TcpDecoder as _;
    crate::protocol::LengthPrefix.decode(buffer)
}

/// 入站 `x-request-id`：接受时原样沿用。
pub fn request_id(headers: &HeaderMap) -> Option<Arc<str>> {
    crate::protocol::http::inbound_request_id(headers)
}

/// W3C `traceparent`：返回 trace id 与 parent id。
pub fn trace_parent(headers: &HeaderMap) -> Option<([u8; 16], [u8; 8])> {
    crate::protocol::http::trace_parent(headers).map(|trace| (trace.trace_id, trace.parent_id))
}

/// channels 协议的客户端控制帧（`subscribe`、`unsubscribe`），返回是否解出。
pub fn channel_request(data: &[u8]) -> bool {
    crate::protocol::fuzz_channel_request(data)
}

/// 跨进程 dispatch 帧的拆键与信封解码，返回是否解出。
pub fn dispatch_envelope(frame: &[u8]) -> bool {
    crate::mailbox::dispatch_envelope(frame)
}

/// `stat --remote` 与 `--cluster` 对远端 `/stat` 响应体和 Fabric 成员应答的解码，解出的快照再做一次汇总，返回是否解出。
pub fn node_stat(body: &[u8]) -> bool {
    crate::app::cli::stat::decode_and_aggregate(body)
}

/// 维护放行：字节当作 Cookie 头与请求路径，返回是否放行。
pub fn maintenance_bypass(data: &[u8]) -> bool {
    crate::protocol::http::maintenance::fuzz_bypass(data)
}

/// 流式 gRPC 请求方向的单条消息上限：按 chunks 依次喂入，返回整条流是否放行。
pub fn grpc_message_limit<'a>(limit: usize, chunks: impl IntoIterator<Item = &'a [u8]>) -> bool {
    crate::protocol::http::grpc_stream::admits_chunks(limit, chunks)
}
