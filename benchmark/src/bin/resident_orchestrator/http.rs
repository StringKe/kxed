//! 最小 HTTP/1.1 客户端：orchestrator 只需要 `POST /counter/{id}`、`POST /read/{id}`、
//! `POST /block/{id}`、`GET /stored/{id}`、`GET /probe`、`GET /readyz` 与
//! `GET /metrics`，不引入完整 HTTP client 依赖。

use std::net::SocketAddr;
use std::time::Duration;
use tokio::io::{AsyncReadExt, AsyncWriteExt};
use tokio::net::TcpStream;

const READ_TIMEOUT: Duration = Duration::from_secs(5);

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

/// 进程侧探针：HTTP 端点交给 Resident 的调用数、handler 真正开始执行的次数与 fence CAS 拒绝的次数。
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(super) struct Probe {
    pub pid: u32,
    pub dispatched: u64,
    pub entered: u64,
    pub rejected: u64,
}

/// 存储文件里当前的 `(fence, value)`，不经过 Resident。
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(super) struct Stored {
    pub fence: u64,
    pub value: u64,
}

async fn request(addr: SocketAddr, method: &str, path: &str) -> Result<(u16, String), String> {
    request_within(addr, method, path, READ_TIMEOUT).await
}

async fn request_within(
    addr: SocketAddr,
    method: &str,
    path: &str,
    read_timeout: Duration,
) -> Result<(u16, String), String> {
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
    tokio::time::timeout(read_timeout, stream.read_to_end(&mut buffer))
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
    outcome(request(addr, "POST", &format!("/counter/{id}")).await)
}

/// 只读调用：激活实体但不写存储，应答里的 `value` 是存储当前值。
pub(super) async fn read(addr: SocketAddr, id: &str) -> Outcome {
    outcome(request(addr, "POST", &format!("/read/{id}")).await)
}

/// 慢调用：读超时必须留在 `millis` 之外，否则 orchestrator 自己先放弃，
/// 看不到 handler 迟到完成时的应答。
pub(super) async fn block(addr: SocketAddr, id: &str, millis: u64, read: Duration) -> Outcome {
    outcome(request_within(addr, "POST", &format!("/block/{id}?millis={millis}"), read).await)
}

fn outcome(result: Result<(u16, String), String>) -> Outcome {
    match result {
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

async fn json(addr: SocketAddr, path: &str) -> Option<kxed::serde_json::Value> {
    match request(addr, "GET", path).await {
        Ok((200, body)) => kxed::serde_json::from_str(&body).ok(),
        _ => None,
    }
}

pub(super) async fn probe(addr: SocketAddr) -> Option<Probe> {
    let value = json(addr, "/probe").await?;
    Some(Probe {
        pid: u32::try_from(value.get("pid")?.as_u64()?).ok()?,
        dispatched: value.get("dispatched")?.as_u64()?,
        entered: value.get("entered")?.as_u64()?,
        rejected: value.get("rejected")?.as_u64()?,
    })
}

pub(super) async fn stored(addr: SocketAddr, id: &str) -> Option<Stored> {
    let value = json(addr, &format!("/stored/{id}")).await?;
    Some(Stored {
        fence: value.get("fence")?.as_u64()?,
        value: value.get("value")?.as_u64()?,
    })
}

pub(super) async fn ready(addr: SocketAddr) -> bool {
    matches!(request(addr, "GET", "/readyz").await, Ok((200, _)))
}

/// `/readyz` 的三态：可达且 200、可达但非 200、不可达。R6 的可选断言要区分
/// 「探针翻成 503」与「进程根本连不上」。
pub(super) async fn ready_status(addr: SocketAddr) -> Option<u16> {
    request(addr, "GET", "/readyz")
        .await
        .ok()
        .map(|(status, _)| status)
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
