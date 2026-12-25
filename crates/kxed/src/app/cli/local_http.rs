//! 内建运维命令共享的本机 HTTP/1 轻客户端与监听地址解析（复用 `hyper`，零额外依赖）。

use super::exit;
use crate::AppErr;
use crate::app::{AddrFile, App};
use crate::server::RuntimeConfig;
use hyper_util::rt::TokioIo;
use kxed_core::command::usage_error;
use kxed_core::http::Body;
use kxed_core::http::{Method, Request, StatusCode, header};
use std::net::{IpAddr, Ipv4Addr, Ipv6Addr, SocketAddr};
use std::time::Duration;
use tokio::net::TcpStream;
use tokio_util::task::AbortOnDropHandle;

/// 轻客户端单次响应。
pub(crate) struct HttpReply {
    pub(crate) status: StatusCode,
    pub(crate) body: Vec<u8>,
}

/// 解析本机管理端口地址：优先 `server.addr_file` 里的 `management`，回退 `App::management_bind` / `server.management.bind`。
pub(crate) fn local_management(app: &App) -> Result<SocketAddr, AppErr> {
    let repository = app.loader().load().map_err(exit::config_failure)?;
    let server = RuntimeConfig::from_repository(repository)
        .map_err(|error| exit::startup_failure(&*error))?
        .into_parts()
        .server;
    if let Some(addr) = read_addr_file(server.addr_file.as_deref(), true) {
        return Ok(addr);
    }
    app.management_addr
        .or(server.management)
        .map(dialable)
        .ok_or_else(|| usage_error("server.management.bind is not set; pass --addr <HOST:PORT>"))
}

/// 解析本机探针地址（`/readyz`、`/healthz`）：优先管理端口，未配置时回退 HTTP 监听端口。
pub(crate) fn local_probe_addr(app: &App) -> Result<SocketAddr, AppErr> {
    let repository = app.loader().load().map_err(exit::config_failure)?;
    let server = RuntimeConfig::from_repository(repository)
        .map_err(|error| exit::startup_failure(&*error))?
        .into_parts()
        .server;
    if let Some(addr) = read_addr_file(server.addr_file.as_deref(), false) {
        return Ok(addr);
    }
    Ok(dialable(
        app.management_addr
            .or(server.management)
            .or(app.http_addr)
            .unwrap_or(server.http),
    ))
}

/// 显式 `--addr HOST:PORT` 优先（支持 DNS 解析），未指定时使用已解析的本机回退地址。
pub(crate) async fn resolve_target(
    explicit: Option<&str>,
    fallback: Option<SocketAddr>,
) -> Result<SocketAddr, AppErr> {
    let Some(raw) = explicit.filter(|value| !value.is_empty()) else {
        return fallback
            .ok_or_else(|| usage_error("target address is required; pass --addr <HOST:PORT>"));
    };
    if let Ok(addr) = raw.parse::<SocketAddr>() {
        return Ok(dialable(addr));
    }
    let mut resolved = tokio::net::lookup_host(raw).await.map_err(|error| {
        AppErr::new(
            StatusCode::SERVICE_UNAVAILABLE,
            format!("cannot resolve {raw}: {error}"),
        )
    })?;
    resolved.next().map(dialable).ok_or_else(|| {
        AppErr::new(
            StatusCode::SERVICE_UNAVAILABLE,
            format!("{raw} resolved to no address"),
        )
    })
}

/// 通配 bind 不能作为目的地址，换成同协议族的回环地址。
pub(crate) fn dialable(bind: SocketAddr) -> SocketAddr {
    let ip = match bind.ip() {
        IpAddr::V4(ip) if ip.is_unspecified() => IpAddr::V4(Ipv4Addr::LOCALHOST),
        IpAddr::V6(ip) if ip.is_unspecified() => IpAddr::V6(Ipv6Addr::LOCALHOST),
        ip => ip,
    };
    SocketAddr::new(ip, bind.port())
}

/// 向目标地址发起带超时的单次 HTTP/1 请求。
pub(crate) async fn request(
    method: Method,
    addr: SocketAddr,
    path: &str,
    timeout: Duration,
    limit: usize,
) -> Result<HttpReply, String> {
    tokio::time::timeout(timeout, send_once(method, addr, path, limit))
        .await
        .map_err(|_| format!("no answer within {}ms", timeout.as_millis()))?
}

async fn send_once(
    method: Method,
    addr: SocketAddr,
    path: &str,
    limit: usize,
) -> Result<HttpReply, String> {
    let stream = TcpStream::connect(addr)
        .await
        .map_err(|error| format!("cannot connect to {addr}: {error}"))?;
    let (mut sender, connection) = hyper::client::conn::http1::handshake(TokioIo::new(stream))
        .await
        .map_err(|error| format!("HTTP handshake failed: {error}"))?;
    let _connection = AbortOnDropHandle::new(tokio::spawn(connection));
    let request = Request::builder()
        .method(method)
        .uri(path)
        .header(header::HOST, addr.to_string())
        .body(Body::empty())
        .map_err(|error| error.to_string())?;
    let response = sender
        .send_request(request)
        .await
        .map_err(|error| format!("request failed: {error}"))?;
    let status = response.status();
    let body = kxed_core::http::to_bytes(Body::new(response.into_body()), limit)
        .await
        .map_err(|error| format!("cannot read response: {error}"))?;
    Ok(HttpReply {
        status,
        body: body.to_vec(),
    })
}

fn read_addr_file(path: Option<&std::path::Path>, management_only: bool) -> Option<SocketAddr> {
    let path = path?;
    match AddrFile::read(path) {
        Ok(AddrFile {
            management: Some(addr),
            ..
        }) => Some(dialable(addr)),
        Ok(AddrFile { http, .. }) if !management_only => Some(dialable(http)),
        Ok(_) => None,
        Err(error) if error.kind() == std::io::ErrorKind::NotFound => None,
        Err(error) => {
            tracing::warn!(
                target: "kxed::cli",
                path = %path.display(),
                error = %error,
                "server.addr_file is unreadable; falling back to configured bind"
            );
            None
        }
    }
}
