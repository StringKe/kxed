//! livewire_forward 集成测试的共享 harness：裸 HTTP 客户端、metrics 读取、
//! 脚本化 fabric peer 与集群引导。

#![cfg(feature = "livewire")]

use bytes::Bytes;
use kxed::{App, RuntimeConfig};
use kxed_fabric::{
    AskHandlerError, Envelope, EnvelopeParts, FabricConfig, FabricHandle, InboundMode,
    MailboxHandler, NodeCapabilities, NodeId, ReplyParts,
};
use std::future::Future;
use std::net::SocketAddr;
use std::pin::Pin;
use std::sync::{Arc, Mutex};
use std::time::Duration;
use tokio::io::{AsyncReadExt, AsyncWriteExt};

pub(crate) struct Response {
    pub(crate) status: u16,
    pub(crate) headers: String,
    pub(crate) body: String,
}

pub(crate) async fn request(addr: SocketAddr, request: &str) -> Response {
    let mut stream = tokio::net::TcpStream::connect(addr).await.unwrap();
    let request = request.replacen("HTTP/1.1\r\n", &format!("HTTP/1.1\r\nHost: {addr}\r\n"), 1);
    stream.write_all(request.as_bytes()).await.unwrap();
    let mut response = Vec::new();
    stream.read_to_end(&mut response).await.unwrap();
    let response = String::from_utf8(response).unwrap();
    let (headers, body) = response.split_once("\r\n\r\n").unwrap();
    let status = headers
        .lines()
        .next()
        .unwrap()
        .split_whitespace()
        .nth(1)
        .unwrap()
        .parse()
        .unwrap();
    Response {
        status,
        headers: headers.to_ascii_lowercase(),
        body: body.to_string(),
    }
}

pub(crate) async fn get_metrics(addr: SocketAddr) -> String {
    request(addr, "GET /metrics HTTP/1.1\r\nConnection: close\r\n\r\n")
        .await
        .body
}

pub(crate) fn metric_value(metrics: &str, line_prefix: &str) -> Option<u64> {
    metrics
        .lines()
        .find(|line| line.starts_with(line_prefix))
        .and_then(|line| line.rsplit(' ').next())
        .and_then(|value| value.parse().ok())
}

pub(crate) fn attribute<'a>(html: &'a str, name: &str) -> &'a str {
    let marker = format!("{name}=\"");
    let value = html.split_once(&marker).unwrap().1;
    value.split_once('"').unwrap().0
}

pub(crate) async fn mount_page(addr: SocketAddr) -> (String, String, String, u64) {
    let page = request(addr, "GET /forward HTTP/1.1\r\nConnection: close\r\n\r\n").await;
    assert_eq!(page.status, 200, "{}", page.body);
    let token = attribute(&page.body, "data-livewire-page").to_string();
    let connection = attribute(&page.body, "data-livewire-connection").to_string();
    let csrf = attribute(&page.body, "data-livewire-csrf").to_string();
    (token, connection, csrf, 0)
}

pub(crate) fn event_body(page: &str, connection: &str, csrf: &str, revision: u64) -> String {
    format!(
        r#"{{"version":1,"connection":"{connection}","page":"{page}","csrf":"{csrf}","revision":{revision},"event_id":"e1","kind":"event","target":"noop","payload":{{}},"updates":[],"calls":[{{"method":"noop","params":[],"metadata":{{}}}}]}}"#
    )
}

pub(crate) fn remount_body(page: &str, connection: &str, csrf: &str) -> String {
    format!(
        r#"{{"version":1,"connection":"{connection}","page":"{page}","csrf":"{csrf}","revision":0,"event_id":"r1","kind":"remount","target":"/forward","updates":[],"calls":[]}}"#
    )
}

pub(crate) async fn post_message(addr: SocketAddr, body: &str) -> Response {
    request(
        addr,
        &format!(
            "POST /_livewire HTTP/1.1\r\nContent-Type: application/json\r\nConnection: close\r\nContent-Length: {}\r\n\r\n{body}",
            body.len()
        ),
    )
    .await
}

pub(crate) fn config_with(overrides: &[(&str, serde_json::Value)]) -> RuntimeConfig {
    let mut loader = kxed::ConfigLoader::testing()
        .with_override("fabric.cluster.bind", "127.0.0.1:0")
        .unwrap()
        .with_override("fabric.gossip.bind", "127.0.0.1:0")
        .unwrap()
        .with_override("server.http.bind", "127.0.0.1:0")
        .unwrap()
        .with_override("server.tcp.bind", "127.0.0.1:0")
        .unwrap()
        .with_override("server.udp.bind", "127.0.0.1:0")
        .unwrap();
    for (path, value) in overrides {
        loader = loader.with_override(path, value.clone()).unwrap();
    }
    RuntimeConfig::from_repository(loader.load().unwrap()).unwrap()
}

/// 脚本化 owner：按 op 记录收到的请求并返回罐头 LwReply。
pub(crate) struct ScriptedOwner {
    pub(crate) seen: Mutex<Vec<&'static str>>,
}

impl MailboxHandler for ScriptedOwner {
    fn on_tell(&self, _env: Envelope) {}

    // trait 默认实现对非空 metadata 的 parts 一律 NoRoute；脚本 owner 必须显式
    // 放行 KIND_LIVEWIRE 的 segmented 帧，等价于 mailbox router 的 parts 表。
    fn admit_parts(
        &self,
        _mode: InboundMode,
        _parts: &EnvelopeParts,
    ) -> Result<(), kxed_fabric::Reject> {
        Ok(())
    }

    fn admit_envelope_parts(
        &self,
        _mode: InboundMode,
        _parts: &mut EnvelopeParts,
    ) -> Result<(), kxed_fabric::Reject> {
        Ok(())
    }

    fn on_ask(
        &self,
        _env: Envelope,
    ) -> Pin<Box<dyn Future<Output = Result<Bytes, AskHandlerError>> + Send>> {
        Box::pin(async { Err(AskHandlerError::TooLarge) })
    }

    fn on_ask_parts(
        &self,
        parts: EnvelopeParts,
    ) -> Pin<Box<dyn Future<Output = Result<ReplyParts, AskHandlerError>> + Send>> {
        let header = String::from_utf8_lossy(parts.metadata()).into_owned();
        let op = if header.contains("\"Render\"") {
            "Render"
        } else if header.contains("\"Message\"") {
            "Message"
        } else if header.contains("\"UploadAuth\"") {
            "UploadAuth"
        } else if header.contains("\"UploadCommit\"") {
            "UploadCommit"
        } else {
            "Other"
        };
        self.seen.lock().unwrap().push(op);
        let body: &[u8] = if op == "UploadAuth" {
            br#"{"ticket":7}"#
        } else {
            b"canned-owner-reply"
        };
        Box::pin(async move {
            ReplyParts::segmented(
                Bytes::from_static(br#"{"Inline":{"http_status":200,"session":null}}"#),
                Bytes::from_static(body),
            )
        })
    }
}

/// 端口交给内核在 bind 时选：先预留再 bind 会在两步之间留一个窗口，并行用例
/// 可能抢到同一个号，`FabricHandle::boot` 随机以 AddrInUse 失败。boot 会把
/// advertise 的端口回填成真实端口，调用方之后读 `gossip_advertise()` 即可。
pub(crate) fn ephemeral_loopback() -> SocketAddr {
    "127.0.0.1:0".parse().unwrap()
}

pub(crate) fn peer_tag(peer: &FabricHandle) -> String {
    let tag = kxed_fabric::placement::pinned_tag(peer.local_id(), peer.local_generation());
    tag.iter().map(|byte| format!("{byte:02x}")).collect()
}

pub(crate) fn upload_request(page: &str, body: &str) -> String {
    format!(
        "POST /_livewire/upload HTTP/1.1\r\nContent-Type: application/octet-stream\r\nx-kxed-page: {page}\r\nx-kxed-connection: conn-peer\r\nx-kxed-csrf: csrf-peer\r\nx-kxed-revision: 0\r\nx-kxed-upload-field: field%3Aavatar\r\nx-kxed-upload-name: avatar.png\r\nx-kxed-upload-type: image%2Fpng\r\nConnection: close\r\nContent-Length: {}\r\n\r\n{body}",
        body.len()
    )
}

pub(crate) async fn peer_fabric(node: u128) -> FabricHandle {
    let cluster_addr = ephemeral_loopback();
    let gossip_addr = ephemeral_loopback();
    let config = FabricConfig {
        node_id: NodeId(node),
        generation: 1,
        cluster_id: "kxed".to_string(),
        capabilities: NodeCapabilities::PUBLIC_CONNECTIONS,
        cluster_bind: cluster_addr,
        gossip_bind: gossip_addr,
        cluster_advertise: cluster_addr,
        gossip_advertise: gossip_addr,
        seeds: vec![],
        placement_quorum: 1,
        psk: None,
        explicit_identity: true,
    };
    FabricHandle::boot(
        config,
        Arc::new(ScriptedOwner {
            seen: Mutex::new(Vec::new()),
        }),
    )
    .await
    .expect("peer boot")
}

pub(crate) async fn start_app(
    config: RuntimeConfig,
    plugin: kxed::plugins::livewire::LivewirePlugin,
) -> kxed::Running {
    App::new()
        .runtime_config(config)
        .http_bind("127.0.0.1:0".parse().unwrap())
        .plugin(plugin)
        .start()
        .await
        .unwrap()
}

pub(crate) async fn wait_convergence(peer: &FabricHandle) {
    let deadline = tokio::time::Instant::now() + Duration::from_secs(10);
    loop {
        if peer.live_nodes().len() == 2 && peer.placement_agreement().holds() {
            return;
        }
        assert!(
            tokio::time::Instant::now() < deadline,
            "cluster did not converge"
        );
        tokio::time::sleep(Duration::from_millis(50)).await;
    }
}
