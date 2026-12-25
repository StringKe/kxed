use kxed::http::HttpListenerService;
use kxed::http::response::IntoResponse;
use kxed::http::{HeaderMap, StatusCode};
use kxed::plugin::{Plugin, PluginResult, PluginRun, PluginStop};
use kxed::plugins::rpc::jsonrpc::{
    JsonRpcAuthFailure, JsonRpcAuthenticator, JsonRpcCaller, JsonRpcFuture,
    JsonRpcProtocolErrorCtx, JsonRpcProtocolErrorKind, JsonRpcRouter, JsonRpcStrictSingleOptions,
};
use kxed::prelude::*;
use serde_json::json;
use std::net::{IpAddr, Ipv4Addr, SocketAddr, UdpSocket};
use std::sync::atomic::{AtomicUsize, Ordering};
use std::sync::{Arc, Mutex};
use tokio::io::{AsyncReadExt, AsyncWriteExt};
use tokio::sync::Notify;

pub(crate) struct StaticTokenAuth {
    pub(crate) expected: &'static str,
    pub(crate) calls: Arc<AtomicUsize>,
}

impl JsonRpcAuthenticator for StaticTokenAuth {
    fn authenticate<'a>(
        &'a self,
        _ctx: &'a AppCtx,
        headers: &'a HeaderMap,
    ) -> JsonRpcFuture<'a, Result<JsonRpcCaller, JsonRpcAuthFailure>> {
        self.calls.fetch_add(1, Ordering::SeqCst);
        let token = headers
            .get("x-internal-token")
            .and_then(|value| value.to_str().ok())
            .map(str::to_owned);
        let expected = self.expected;
        Box::pin(async move {
            if token.as_deref() == Some(expected) {
                Ok(JsonRpcCaller::new("aggregator"))
            } else {
                Err(JsonRpcAuthFailure::http(
                    AppErr::new(StatusCode::UNAUTHORIZED, "unauthorized internal caller")
                        .with_code("unauthorized"),
                ))
            }
        })
    }
}

pub(crate) struct SharedStateTag(pub(crate) &'static str);

pub(crate) struct OrderRecorder {
    pub(crate) events: Arc<Mutex<Vec<&'static str>>>,
}

impl Plugin for OrderRecorder {
    async fn start(&mut self, _ctx: PluginRun) -> PluginResult {
        Ok(())
    }

    async fn shutdown(&mut self, _ctx: PluginStop) -> PluginResult {
        self.events.lock().unwrap().push("plugin_shutdown");
        Ok(())
    }
}

pub(crate) async fn post_raw(
    addr: SocketAddr,
    path: &str,
    headers: &[(&str, &str)],
    body: &str,
) -> (u16, String) {
    let mut stream = tokio::net::TcpStream::connect(addr).await.unwrap();
    let mut req = format!(
        "POST {path} HTTP/1.1\r\nHost: {addr}\r\nContent-Length: {}\r\nConnection: close\r\n",
        body.len()
    );
    for (name, value) in headers {
        req.push_str(&format!("{name}: {value}\r\n"));
    }
    req.push_str("\r\n");
    req.push_str(body);
    stream.write_all(req.as_bytes()).await.unwrap();
    let mut buf = Vec::new();
    stream.read_to_end(&mut buf).await.unwrap();
    parse_http_response(&buf)
}

pub(crate) async fn get_raw(addr: SocketAddr, path: &str) -> (u16, String) {
    let mut stream = tokio::net::TcpStream::connect(addr).await.unwrap();
    let req = format!("GET {path} HTTP/1.1\r\nHost: {addr}\r\nConnection: close\r\n\r\n");
    stream.write_all(req.as_bytes()).await.unwrap();
    let mut buf = Vec::new();
    stream.read_to_end(&mut buf).await.unwrap();
    parse_http_response(&buf)
}

fn parse_http_response(buf: &[u8]) -> (u16, String) {
    let text = String::from_utf8_lossy(buf);
    let status: u16 = text
        .lines()
        .next()
        .unwrap()
        .split_whitespace()
        .nth(1)
        .unwrap()
        .parse()
        .unwrap();
    let body = text
        .split_once("\r\n\r\n")
        .map(|(_, body)| body.to_owned())
        .unwrap_or_default();
    (status, body)
}

/// 探测本机非回环出口 IPv4（无外网卡的纯隔离容器返回 None）。
pub(crate) fn detect_non_loopback_ipv4() -> Option<Ipv4Addr> {
    let socket = UdpSocket::bind("0.0.0.0:0").ok()?;
    socket.connect("192.0.2.1:80").ok()?;
    match socket.local_addr().ok()?.ip() {
        IpAddr::V4(ip) if !ip.is_loopback() && !ip.is_unspecified() => Some(ip),
        _ => None,
    }
}

pub(crate) fn build_rtp_service(
    auth_calls: Arc<AtomicUsize>,
    events: Arc<Mutex<Vec<&'static str>>>,
    slow_entered: Arc<Notify>,
    slow_release: Arc<Notify>,
) -> HttpListenerService {
    JsonRpcRouter::new()
        .with_path("/internal/rtp")
        .with_strict_single(JsonRpcStrictSingleOptions::new().with_auth_before_parse(true))
        .with_require_object_params(true)
        .with_authenticator(Arc::new(StaticTokenAuth {
            expected: "secret-rtp-token",
            calls: auth_calls,
        }))
        .with_protocol_error_formatter(Arc::new(|ctx: JsonRpcProtocolErrorCtx<'_>| {
            let status = match ctx.kind {
                JsonRpcProtocolErrorKind::ParseError | JsonRpcProtocolErrorKind::InvalidRequest => {
                    StatusCode::BAD_REQUEST
                }
                _ => StatusCode::UNPROCESSABLE_ENTITY,
            };
            (
                status,
                kxed::http::extract::Json(json!({
                    "jsonrpc": "2.0",
                    "id": ctx.id,
                    "error": { "code": ctx.error.code, "message": ctx.error.message },
                    "custom_protocol_error": true,
                })),
            )
                .into_response()
        }))
        .with_method_handler("rtp.set", |call| async move {
            let tag = call.ctx.require_state::<SharedStateTag>().unwrap().0;
            Ok(json!({
                "ok": true,
                "caller": call.caller.map(|c| c.subject),
                "tag": tag,
                "params": call.params,
            }))
        })
        .with_method_handler("rtp.slow", move |_call| {
            let events = Arc::clone(&events);
            let slow_entered = Arc::clone(&slow_entered);
            let slow_release = Arc::clone(&slow_release);
            async move {
                slow_entered.notify_waiters();
                slow_release.notified().await;
                events.lock().unwrap().push("dedicated_request_finished");
                Ok(json!({ "drained": true }))
            }
        })
        .into_listener_service()
        .expect("build strict jsonrpc service")
        .with_bind_addr(SocketAddr::from((Ipv4Addr::LOCALHOST, 0)))
        .with_loopback_only(true)
}
