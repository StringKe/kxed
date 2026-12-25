//! `fuzz/` 的入口：只转调 facade 私有的入站请求头解析与 dispatch 信封解码，不变式由 fuzz target 断言。

use base64::Engine as _;
use base64::engine::general_purpose::STANDARD;
use bytes::{Bytes, BytesMut};
use kxed_core::http::header::{
    CONNECTION, HOST, SEC_WEBSOCKET_KEY, SEC_WEBSOCKET_PROTOCOL, SEC_WEBSOCKET_VERSION, UPGRADE,
};
use kxed_core::http::middleware::BoxHttpService;
use kxed_core::http::{
    Body, HeaderMap, HeaderName, HeaderValue, Request, Router as CoreRouter, StatusCode, Uri, get,
};
use std::sync::{Arc, OnceLock};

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

fn dispatch_service() -> &'static BoxHttpService {
    static SERVICE: OnceLock<BoxHttpService> = OnceLock::new();
    SERVICE.get_or_init(|| {
        CoreRouter::new()
            .route("/", get(|| async { "root" }))
            .route("/api/users", get(|| async { "users" }))
            .route("/api/items/{id}", get(|| async { "item" }))
            .route("/bot{token}/send", get(|| async { "bot" }))
            .route("/files/{*rest}", get(|| async { "files" }))
            .route("/admin", get(|| async { "admin_no_slash" }))
            .route("/admin/", get(|| async { "admin_slash" }))
            .into_service()
    })
}

/// 路由分发、尾斜杠重定向防开放跳转、路径规范化与 Host 提取；按 `\n` 拆成 `raw_uri\nhost`。
pub fn http_route_dispatch(data: &[u8]) -> bool {
    let mut lines = data.split(|byte| *byte == b'\n');
    let Some(raw_uri) = lines.next() else {
        return false;
    };
    if let Ok(path_str) = std::str::from_utf8(raw_uri)
        && let Some(canonical) = kxed_core::canonical_path(path_str)
    {
        assert!(canonical.starts_with('/'));
        assert!(!canonical.split('/').any(|seg| matches!(seg, "." | "..")));
    }
    let Ok(uri) = Uri::try_from(raw_uri) else {
        return false;
    };
    if let Some(location) = crate::protocol::http::safe_redirect_location(&uri) {
        let text = location.to_str().expect("redirect location is ASCII");
        assert!(
            text.starts_with('/') && !text.starts_with("//") && !text.starts_with("/\\"),
            "open redirect location: {text:?}"
        );
    }
    if let Some(host_bytes) = lines.next().filter(|bytes| !bytes.is_empty())
        && let Ok(host_val) = HeaderValue::from_bytes(host_bytes)
    {
        let mut req = Request::builder()
            .uri(uri.clone())
            .body(())
            .expect("fuzz request");
        req.headers_mut().insert(HOST, host_val);
        if let Ok(Some(host)) = crate::protocol::extract_request_host(&req) {
            assert!(!host.is_empty());
            assert!(
                !host
                    .bytes()
                    .any(|b| b.is_ascii_whitespace() || b.is_ascii_control())
            );
        }
    }
    let req_path = uri.path().to_owned();
    let req = Request::builder()
        .uri(uri)
        .body(Body::empty())
        .expect("fuzz dispatch request");
    let svc = dispatch_service();
    static RT: OnceLock<tokio::runtime::Runtime> = OnceLock::new();
    let rt = RT.get_or_init(|| {
        tokio::runtime::Builder::new_current_thread()
            .build()
            .expect("fuzz runtime")
    });
    let res = rt.block_on(svc.call(req));
    if res.status() == StatusCode::OK {
        if req_path == "/admin" {
            let body = rt
                .block_on(kxed_core::http::to_bytes(res.into_body(), 1024))
                .expect("admin body");
            assert_eq!(&body[..], b"admin_no_slash");
        } else if req_path == "/admin/" {
            let body = rt
                .block_on(kxed_core::http::to_bytes(res.into_body(), 1024))
                .expect("admin/ body");
            assert_eq!(&body[..], b"admin_slash");
        }
        return true;
    }
    false
}

const WS_HEADERS: [HeaderName; 6] = [
    UPGRADE,
    CONNECTION,
    SEC_WEBSOCKET_KEY,
    SEC_WEBSOCKET_VERSION,
    HeaderName::from_static("sec-websocket-extensions"),
    SEC_WEBSOCKET_PROTOCOL,
];

/// WebSocket 握手头校验、permessage-deflate 协商与 RFC 6455 Key 派生；每行首字节选头名，其余为头值。
pub fn ws_handshake_parse(data: &[u8]) -> bool {
    let mut headers = HeaderMap::new();
    for line in data.split(|byte| *byte == b'\n') {
        let Some((kind, value)) = line.split_first() else {
            continue;
        };
        let name = WS_HEADERS[usize::from(*kind) % WS_HEADERS.len()].clone();
        if let Ok(value) = HeaderValue::from_bytes(value) {
            headers.append(name, value);
        }
    }
    let is_upgrade = crate::protocol::is_websocket_upgrade(&headers);
    let _deflate = crate::protocol::negotiate_deflate(&headers);
    let key_valid = headers
        .get(&SEC_WEBSOCKET_KEY)
        .filter(|value| !value.is_empty())
        .is_some_and(|key| {
            let accept = crate::protocol::derive_accept_key(key.as_bytes());
            assert_eq!(accept.len(), 28, "SHA-1 base64 accept key is 28 bytes");
            assert_eq!(
                accept,
                crate::protocol::derive_accept_key(key.as_bytes()),
                "derive_accept_key must be deterministic"
            );
            assert!(HeaderValue::from_str(&accept).is_ok());
            STANDARD
                .decode(key.as_bytes())
                .is_ok_and(|decoded| decoded.len() == 16)
        });
    let has_conn_upgrade = headers
        .get_all(&CONNECTION)
        .iter()
        .filter_map(|v| v.to_str().ok())
        .flat_map(|v| v.split(','))
        .any(|token| token.trim().eq_ignore_ascii_case("upgrade"));
    let version_13 = headers
        .get(&SEC_WEBSOCKET_VERSION)
        .is_some_and(|v| v.as_bytes() == b"13");
    is_upgrade && has_conn_upgrade && version_13 && key_valid
}
