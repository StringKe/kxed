//! 最小 HTTP/1.1 客户端：orchestrator 只需要 `POST /counter/{id}`、`GET /readyz`
//! 与 `GET /metrics`，不引入完整 HTTP client 依赖。

use std::net::SocketAddr;
use std::time::Duration;
use tokio::io::{AsyncReadExt, AsyncWriteExt};
use tokio::net::TcpStream;

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(super) struct CounterReply {
    pub pid: u32,
    pub value: u64,
    pub fence: u64,
}

/// 一次 counter 调用的三种结局：成功、被明确拒绝（可重试或终局）、连不上进程。
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(super) enum Outcome {
    Reply(CounterReply),
    Status(u16),
    Unreachable,
}

async fn request(addr: SocketAddr, method: &str, path: &str) -> Result<(u16, String), String> {
    let connect = tokio::time::timeout(Duration::from_millis(500), TcpStream::connect(addr))
        .await
        .map_err(|_| "connect timeout".to_string())?
        .map_err(|error| error.to_string())?;
    let mut stream = connect;
    let raw = format!(
        "{method} {path} HTTP/1.1\r\nHost: {addr}\r\nConnection: close\r\nContent-Length: 0\r\n\r\n"
    );
    stream
        .write_all(raw.as_bytes())
        .await
        .map_err(|error| error.to_string())?;
    let mut buffer = Vec::new();
    tokio::time::timeout(Duration::from_secs(5), stream.read_to_end(&mut buffer))
        .await
        .map_err(|_| "response timeout".to_string())?
        .map_err(|error| error.to_string())?;
    let text = String::from_utf8_lossy(&buffer).into_owned();
    let (head, body) = text
        .split_once("\r\n\r\n")
        .ok_or_else(|| "malformed response".to_string())?;
    let status = head
        .split_whitespace()
        .nth(1)
        .and_then(|code| code.parse::<u16>().ok())
        .ok_or_else(|| "missing status".to_string())?;
    Ok((status, body.to_string()))
}

pub(super) async fn increment(addr: SocketAddr, id: &str) -> Outcome {
    match request(addr, "POST", &format!("/counter/{id}")).await {
        Ok((200, body)) => parse_reply(&body).map_or(Outcome::Status(200), Outcome::Reply),
        Ok((status, _)) => Outcome::Status(status),
        Err(_) => Outcome::Unreachable,
    }
}

fn parse_reply(body: &str) -> Option<CounterReply> {
    let value: kxed::serde_json::Value = kxed::serde_json::from_str(body).ok()?;
    Some(CounterReply {
        pid: u32::try_from(value.get("pid")?.as_u64()?).ok()?,
        value: value.get("value")?.as_u64()?,
        fence: value.get("fence")?.as_u64()?,
    })
}

pub(super) async fn ready(addr: SocketAddr) -> bool {
    matches!(request(addr, "GET", "/readyz").await, Ok((200, _)))
}

pub(super) async fn metrics(addr: SocketAddr) -> Option<String> {
    match request(addr, "GET", "/metrics").await {
        Ok((200, body)) => Some(body),
        _ => None,
    }
}

/// 精确匹配一行 `name value`（含 label 的 series 需要传完整前缀）。
pub(super) fn metric(text: &str, series: &str) -> Option<f64> {
    text.lines().find_map(|line| {
        let (name, value) = line.rsplit_once(' ')?;
        (name == series).then(|| value.parse::<f64>().ok())?
    })
}
