//! 最小 HTTP/1.1 客户端：orchestrator 只需要 `POST /counter/{id}`、`POST /read/{id}`、`POST /block/{id}`、`POST /release/{id}`、`GET /slow`、`GET /stored/{id}`、`GET /probe`、`GET /readyz` 与 `GET /metrics`，不引入完整 HTTP client 依赖。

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

/// 一次 counter 调用的结局。`Unreachable` 表示连接没建立、请求一定没执行；
/// `Lost` 表示请求已写出但没拿到完整应答，handler 可能已经执行并提交。
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(super) enum Outcome {
    Reply(CounterReply),
    Status(u16),
    Unreachable,
    Lost,
}

enum Failure {
    NotSent,
    Lost,
}

/// 进程侧探针：HTTP 端点交给 Resident 的调用数、handler 真正开始执行的次数与 fence CAS 拒绝的次数。
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(super) struct Probe {
    pub pid: u32,
    pub dispatched: u64,
    pub entered: u64,
    pub rejected: u64,
    pub uptime_ms: u64,
    pub wall_ms: u64,
}

/// 存储文件里当前的 `(fence, value)`，不经过 Resident。
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(super) struct Stored {
    pub fence: u64,
    pub value: u64,
}

async fn request(addr: SocketAddr, method: &str, path: &str) -> Result<(u16, String), Failure> {
    request_for(addr, method, path, READ_TIMEOUT).await
}

async fn request_for(
    addr: SocketAddr,
    method: &str,
    path: &str,
    read_timeout: Duration,
) -> Result<(u16, String), Failure> {
    let mut stream = tokio::time::timeout(Duration::from_millis(500), TcpStream::connect(addr))
        .await
        .map_err(|_| Failure::NotSent)?
        .map_err(|_| Failure::NotSent)?;
    let raw = format!(
        "{method} {path} HTTP/1.1\r\nHost: {addr}\r\nConnection: close\r\nContent-Length: 0\r\n\r\n"
    );
    // 写入中途失败时对端可能已收到完整请求，因此从这里起一律按结果未知处理。
    stream
        .write_all(raw.as_bytes())
        .await
        .map_err(|_| Failure::Lost)?;
    let mut buffer = Vec::new();
    tokio::time::timeout(read_timeout, stream.read_to_end(&mut buffer))
        .await
        .map_err(|_| Failure::Lost)?
        .map_err(|_| Failure::Lost)?;
    let text = String::from_utf8_lossy(&buffer).into_owned();
    let (head, body) = text.split_once("\r\n\r\n").ok_or(Failure::Lost)?;
    let status = head
        .split_whitespace()
        .nth(1)
        .and_then(|code| code.parse::<u16>().ok())
        .ok_or(Failure::Lost)?;
    Ok((status, body.to_string()))
}

pub(super) async fn increment(addr: SocketAddr, id: &str) -> Outcome {
    outcome(request(addr, "POST", &format!("/counter/{id}")).await)
}

/// 只读调用：激活实体但不写存储，应答里的 `value` 是存储当前值。
pub(super) async fn read(addr: SocketAddr, id: &str) -> Outcome {
    outcome(request(addr, "POST", &format!("/read/{id}")).await)
}

/// C1：激活或命中 `Account`，应答的 `value` 恒为 0。
pub(super) async fn account(addr: SocketAddr, id: &str) -> Outcome {
    outcome(request(addr, "POST", &format!("/account/{id}")).await)
}

/// 慢调用：读超时必须留在 `millis` 之外，否则 orchestrator 自己先放弃，看不到 handler 迟到完成时的应答。
pub(super) async fn block(addr: SocketAddr, id: &str, millis: u64, read: Duration) -> Outcome {
    outcome(request_for(addr, "POST", &format!("/block/{id}?millis={millis}"), read).await)
}

/// self-drain 的 HTTP 负载：应答体只有 pid，成功即 `Status(200)`。
pub(super) async fn slow(addr: SocketAddr, millis: u64) -> Outcome {
    outcome(request(addr, "GET", &format!("/slow?millis={millis}")).await)
}

pub(super) async fn release(addr: SocketAddr, id: &str) -> bool {
    matches!(
        request(addr, "POST", &format!("/release/{id}")).await,
        Ok((204, _))
    )
}

fn outcome(result: Result<(u16, String), Failure>) -> Outcome {
    match result {
        Ok((200, body)) => parse_reply(&body).map_or(Outcome::Status(200), Outcome::Reply),
        Ok((status, _)) => Outcome::Status(status),
        Err(Failure::NotSent) => Outcome::Unreachable,
        Err(Failure::Lost) => Outcome::Lost,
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
        uptime_ms: value.get("uptime_ms")?.as_u64()?,
        wall_ms: value.get("wall_ms")?.as_u64()?,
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

/// `/readyz` 的三态：可达且 200、可达但非 200、不可达；R6 的可选断言要区分「探针翻成 503」与「进程根本连不上」。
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

#[cfg(test)]
mod tests {
    use super::{increment, Outcome};
    use tokio::io::AsyncReadExt;
    use tokio::net::TcpListener;

    #[tokio::test]
    async fn a_request_the_peer_received_but_never_answered_is_lost() {
        let listener = TcpListener::bind("127.0.0.1:0").await.unwrap();
        let addr = listener.local_addr().unwrap();
        let server = tokio::spawn(async move {
            let (mut stream, _) = listener.accept().await.unwrap();
            let mut buffer = [0u8; 256];
            let _ = stream.read(&mut buffer).await;
        });
        assert_eq!(increment(addr, "room").await, Outcome::Lost);
        server.await.unwrap();
    }

    #[tokio::test]
    async fn a_refused_connection_is_unreachable() {
        // 端口 0 不能被监听，连接必然失败；释放过的临时端口可能被本机其他进程重新占用。
        let addr = std::net::SocketAddr::from(([127, 0, 0, 1], 0));
        assert_eq!(increment(addr, "room").await, Outcome::Unreachable);
    }
}
