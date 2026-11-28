use futures_util::SinkExt;
use serde_json::{json, Value};
use std::net::SocketAddr;
use tokio::io::{AsyncReadExt, AsyncWriteExt};

/// 子进程节点从这个变量继承父进程的集群名。
pub(crate) const CLUSTER_ENV: &str = "KXED_TEST_FABRIC_CHILD_CLUSTER_ID";

/// 同机并发的测试进程都在 127.0.0.1 的临时端口上组网，共用缺省集群名时会经复用的端口互相入网。
/// nextest 每个用例一个进程，集群名带进程号即每个用例一个集群；App、对端与子进程节点都读这里。
pub(crate) fn cluster_id() -> String {
    std::env::var(CLUSTER_ENV).unwrap_or_else(|_| format!("kxed-test-{}", std::process::id()))
}

pub(super) struct Mounted {
    connection: String,
    page: String,
    csrf: String,
}

impl Mounted {
    pub(super) fn parse(html: &str) -> Self {
        Self {
            connection: attribute(html, "data-livecell-connection"),
            page: attribute(html, "data-livecell-page"),
            csrf: attribute(html, "data-livecell-csrf"),
        }
    }
}

fn attribute(html: &str, name: &str) -> String {
    let prefix = format!("{name}=\"");
    let value = html.split_once(&prefix).expect("attribute").1;
    value.split_once('"').expect("attribute end").0.to_string()
}

pub(super) fn event(
    mounted: &Mounted,
    revision: u64,
    event_id: &str,
    target: &str,
    payload: Value,
) -> Value {
    json!({
        "version": 1,
        "connection": mounted.connection,
        "page": mounted.page,
        "csrf": mounted.csrf,
        "revision": revision,
        "event_id": event_id,
        "kind": "event",
        "target": target,
        "payload": payload,
        "updates": [],
        "calls": [{"method": target, "params": [payload], "metadata": {}}],
    })
}

pub(super) struct HttpResponse {
    pub(super) status: u16,
    pub(super) headers: String,
    pub(super) body: String,
}

pub(super) async fn http(
    addr: SocketAddr,
    method: &str,
    path: &str,
    body: Option<&str>,
) -> HttpResponse {
    let mut stream = tokio::net::TcpStream::connect(addr)
        .await
        .expect("HTTP connect");
    let body = body.unwrap_or_default();
    let request = format!(
        "{method} {path} HTTP/1.1\r\nHost: {addr}\r\nConnection: close\r\nContent-Type: application/json\r\nContent-Length: {}\r\n\r\n{body}",
        body.len()
    );
    stream
        .write_all(request.as_bytes())
        .await
        .expect("HTTP write");
    let mut response = Vec::new();
    stream.read_to_end(&mut response).await.expect("HTTP read");
    let response = String::from_utf8(response).expect("UTF-8 HTTP response");
    let (headers, body) = response.split_once("\r\n\r\n").expect("HTTP response head");
    let status = headers
        .lines()
        .next()
        .expect("status line")
        .split_whitespace()
        .nth(1)
        .expect("status code")
        .parse()
        .expect("numeric status");
    HttpResponse {
        status,
        headers: headers.to_ascii_lowercase(),
        body: body.to_string(),
    }
}

pub(super) async fn ws_send(
    socket: &mut tokio_tungstenite::WebSocketStream<
        tokio_tungstenite::MaybeTlsStream<tokio::net::TcpStream>,
    >,
    message: &Value,
) {
    socket
        .send(tokio_tungstenite::tungstenite::Message::Text(
            message.to_string().into(),
        ))
        .await
        .expect("send Livecell message");
}
