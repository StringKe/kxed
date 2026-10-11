use super::super::builtin::BuiltinOutcome;
use super::super::exit;
use super::aggregate;
use crate::app::{AddrFile, App};
use crate::protocol::http::stat::NodeStat;
use crate::runtime::RuntimeConfig;
use crate::AppErr;
use axum::body::Body;
use axum::http::{header, Request, StatusCode};
use futures_util::future::join_all;
use hyper_util::rt::TokioIo;
use kxed_core::command::usage_error;
use serde::de::DeserializeOwned;
use std::collections::BTreeSet;
use std::net::{IpAddr, Ipv4Addr, Ipv6Addr, SocketAddr};
use std::time::Duration;
use tokio::net::TcpStream;
use tokio_util::task::AbortOnDropHandle;

/// 服务端 operations 端点的超时是 5s，`--cluster` 的单节点期限 2s 也在其内，客户端多留一点余量。
const REQUEST_TIMEOUT: Duration = Duration::from_secs(6);
/// 一个节点的快照连同 plugin 段落的响应体上限；`--cluster` 的上限由它乘成员数上限得到。
pub(super) const NODE_BODY_LIMIT: usize = 1 << 20;
const NOT_SERVED: &str = "server.management.bind is not set on the target";

/// 一个要查询的地址；解析失败的目标也保留下来，在表里占一行 ERROR。
pub(super) struct Target {
    pub(super) label: String,
    pub(super) addr: Result<SocketAddr, String>,
}

/// 主机名解析出的全部地址都展开，Kubernetes headless service 一个名字就能覆盖全部 pod；同一地址只查一次。
/// 空值是不带值的 `--remote`，地址由调用方事先从本机配置推出（`local`）。
pub(super) async fn targets(local: Option<SocketAddr>, values: &[String]) -> Vec<Target> {
    let mut targets = Vec::new();
    let mut seen = BTreeSet::new();
    let mut push = |targets: &mut Vec<Target>, addr: SocketAddr| {
        if seen.insert(addr) {
            targets.push(Target {
                label: addr.to_string(),
                addr: Ok(addr),
            });
        }
    };
    for value in values {
        if value.is_empty() {
            if let Some(addr) = local {
                push(&mut targets, addr);
            }
            continue;
        }
        match tokio::net::lookup_host(value.as_str()).await {
            Ok(resolved) => {
                let mut resolved: Vec<SocketAddr> = resolved.collect();
                resolved.sort_unstable();
                if resolved.is_empty() {
                    targets.push(failed(value, "the name resolved to no address".to_owned()));
                }
                for addr in resolved {
                    push(&mut targets, addr);
                }
            }
            Err(error) => targets.push(failed(value, format!("cannot resolve {value}: {error}"))),
        }
    }
    targets
}

fn failed(value: &str, error: String) -> Target {
    Target {
        label: value.to_owned(),
        addr: Err(error),
    }
}

/// `--remote` 不带值：地址文件记着服务进程实际绑定的地址（`:0` 绑定也拿得到），没有时退回配置的 bind。
/// 两者都只描述本机的服务进程。
pub(super) fn local_management(app: &App) -> Result<SocketAddr, AppErr> {
    let repository = app.loader().load().map_err(exit::config_failure)?;
    let server = RuntimeConfig::from_repository(repository)
        .map_err(|error| exit::startup_failure(&*error))?
        .into_parts()
        .server;
    if let Some(path) = &server.addr_file {
        match AddrFile::read(path) {
            Ok(AddrFile {
                management: Some(addr),
                ..
            }) => return Ok(addr),
            Ok(_) => {}
            Err(error) if error.kind() == std::io::ErrorKind::NotFound => {}
            Err(error) => tracing::warn!(
                target: "kxed::stat",
                path = %path.display(),
                error = %error,
                "server.addr_file is unreadable; falling back to server.management.bind"
            ),
        }
    }
    app.management_addr
        .or(server.management)
        .map(dialable)
        .ok_or_else(|| usage_error("server.management.bind is not set; pass --remote <HOST:PORT>"))
}

/// 通配 bind 不能作为目的地址，换成同协议族的回环地址。
fn dialable(bind: SocketAddr) -> SocketAddr {
    let ip = match bind.ip() {
        IpAddr::V4(ip) if ip.is_unspecified() => IpAddr::V4(Ipv4Addr::LOCALHOST),
        IpAddr::V6(ip) if ip.is_unspecified() => IpAddr::V6(Ipv6Addr::LOCALHOST),
        ip => ip,
    };
    SocketAddr::new(ip, bind.port())
}

pub(super) async fn stat(targets: Vec<Target>, json: bool) -> Result<BuiltinOutcome, AppErr> {
    let fetched = join_all(targets.into_iter().map(|target| async move {
        let stat = match target.addr {
            Ok(addr) => fetch::<NodeStat>(addr, "/stat", NODE_BODY_LIMIT).await,
            Err(error) => Err(error),
        };
        (target.label, stat)
    }))
    .await;
    aggregate::outcome(fetched, json)
}

pub(super) async fn fetch<T: DeserializeOwned>(
    addr: SocketAddr,
    path: &str,
    limit: usize,
) -> Result<T, String> {
    tokio::time::timeout(REQUEST_TIMEOUT, get(addr, path, limit))
        .await
        .map_err(|_| format!("no answer within {}s", REQUEST_TIMEOUT.as_secs()))?
}

async fn get<T: DeserializeOwned>(addr: SocketAddr, path: &str, limit: usize) -> Result<T, String> {
    let stream = TcpStream::connect(addr)
        .await
        .map_err(|error| format!("cannot connect: {error}"))?;
    let (mut sender, connection) = hyper::client::conn::http1::handshake(TokioIo::new(stream))
        .await
        .map_err(|error| format!("HTTP handshake failed: {error}"))?;
    let _connection = AbortOnDropHandle::new(tokio::spawn(connection));
    let request = Request::get(path)
        .header(header::HOST, addr.to_string())
        .body(Body::empty())
        .map_err(|error| error.to_string())?;
    let response = sender
        .send_request(request)
        .await
        .map_err(|error| format!("request failed: {error}"))?;
    let status = response.status();
    let body = axum::body::to_bytes(Body::new(response.into_body()), limit)
        .await
        .map_err(|error| format!("cannot read the response: {error}"))?;
    if status == StatusCode::NOT_FOUND {
        return Err(NOT_SERVED.to_owned());
    }
    if !status.is_success() {
        return Err(format!(
            "HTTP {status}: {}",
            String::from_utf8_lossy(&body).trim()
        ));
    }
    serde_json::from_slice(&body).map_err(|error| format!("not a kxed /stat response: {error}"))
}
