//! livecell_forward 集成测试的共享 harness：裸 HTTP 客户端、metrics 读取、
//! 脚本化 fabric peer 与集群引导。

#![cfg(feature = "livecell")]

use bytes::Bytes;
use kxed::{app::AppCtxAccess as _, app::Running, config::ConfigLoader, App};
use kxed_fabric::{
    AskHandlerError, Envelope, EnvelopeParts, FabricHandle, FabricSettings, InboundMode,
    MailboxHandler, NodeId, ProcessCapabilities, ReplyParts,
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
    let token = attribute(&page.body, "data-livecell-page").to_string();
    let connection = attribute(&page.body, "data-livecell-connection").to_string();
    let csrf = attribute(&page.body, "data-livecell-csrf").to_string();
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
            "POST /_livecell HTTP/1.1\r\nContent-Type: application/json\r\nConnection: close\r\nContent-Length: {}\r\n\r\n{body}",
            body.len()
        ),
    )
    .await
}

pub(crate) fn config_with(overrides: &[(&str, serde_json::Value)]) -> ConfigLoader {
    let mut loader = ConfigLoader::testing()
        .with_override("fabric.cluster.id", crate::support::cluster_id())
        .unwrap()
        .with_override("tasks.storage.url", "sqlite::memory:")
        .unwrap()
        .with_override("fabric.allow_process_local", ["task_storage"])
        .unwrap()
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
    loader
}

/// 脚本化 owner：按 op 记录收到的请求并返回罐头 LcReply。`script` 允许用例覆盖单个 op 的回复元数据与 body，用来断言接入节点对 owner 结论的处置。
pub(crate) struct ScriptedOwner {
    pub(crate) seen: Mutex<Vec<&'static str>>,
    pub(crate) script: Mutex<Vec<(&'static str, String, String)>>,
}

impl ScriptedOwner {
    pub(crate) fn new() -> Arc<Self> {
        Arc::new(Self {
            seen: Mutex::new(Vec::new()),
            script: Mutex::new(Vec::new()),
        })
    }

    pub(crate) fn with_reply(
        self: Arc<Self>,
        op: &'static str,
        metadata: &str,
        body: &str,
    ) -> Arc<Self> {
        self.script
            .lock()
            .unwrap()
            .push((op, metadata.to_string(), body.to_string()));
        self
    }

    pub(crate) fn count(&self, op: &str) -> usize {
        self.seen
            .lock()
            .unwrap()
            .iter()
            .filter(|seen| **seen == op)
            .count()
    }

    fn scripted(&self, op: &str) -> Option<(String, String)> {
        self.script
            .lock()
            .unwrap()
            .iter()
            .find(|(name, _, _)| *name == op)
            .map(|(_, metadata, body)| (metadata.clone(), body.clone()))
    }
}

impl MailboxHandler for ScriptedOwner {
    fn on_tell(&self, _env: Envelope) {}

    // trait 默认实现对非空 metadata 的 parts 一律 NoRoute；脚本 owner 必须显式
    // 放行 KIND_PLUGIN_SESSION 的 segmented 帧，等价于 mailbox router 的 parts 表。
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
        } else if header.contains("\"UploadRelease\"") {
            "UploadRelease"
        } else {
            "Other"
        };
        self.seen.lock().unwrap().push(op);
        if let Some((metadata, body)) = self.scripted(op) {
            return Box::pin(async move {
                ReplyParts::segmented(Bytes::from(metadata), Bytes::from(body))
            });
        }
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
        "POST /_livecell/upload HTTP/1.1\r\nContent-Type: application/octet-stream\r\nx-kxed-page: {page}\r\nx-kxed-connection: conn-peer\r\nx-kxed-csrf: csrf-peer\r\nx-kxed-revision: 0\r\nx-kxed-upload-field: field%3Aavatar\r\nx-kxed-upload-name: avatar.png\r\nx-kxed-upload-type: image%2Fpng\r\nConnection: close\r\nContent-Length: {}\r\n\r\n{body}",
        body.len()
    )
}

pub(crate) async fn peer_fabric(node: u128) -> FabricHandle {
    peer_fabric_with(node, ScriptedOwner::new()).await
}

pub(crate) async fn peer_fabric_with(node: u128, handler: Arc<dyn MailboxHandler>) -> FabricHandle {
    let cluster_addr = ephemeral_loopback();
    let gossip_addr = ephemeral_loopback();
    let config = FabricSettings {
        node_id: NodeId(node),
        generation: 1,
        cluster_id: crate::support::cluster_id(),
        capabilities: ProcessCapabilities::PUBLIC_CONNECTIONS,
        cluster_bind: cluster_addr,
        gossip_bind: gossip_addr,
        cluster_advertise: cluster_addr,
        gossip_advertise: gossip_addr,
        seeds: vec![],
        placement_quorum: 1,
        retire_timeout: std::time::Duration::from_secs(3),
        psk: None,
        explicit_identity: true,
        detector: Default::default(),
    };
    FabricHandle::boot(config, handler)
        .await
        .expect("peer boot")
}

/// mesh session 在 membership 收敛之后还要再建一次连接：收敛即发 ask 会随机
/// 撞上 PeerDead/NoRoute，重试对只读请求安全，PeerDead 的合同就是未送达。
pub(crate) async fn ask_until_ready(
    peer: &FabricHandle,
    dest: NodeId,
    kind: u16,
    header: Bytes,
    payload: Bytes,
) -> ReplyParts {
    let deadline = tokio::time::Instant::now() + kxed_core::testing::EVENT_LIMIT;
    let mut last = String::new();
    while tokio::time::Instant::now() < deadline {
        match peer
            .ask_segmented(
                kxed_fabric::Dest::Node(dest),
                kind,
                header.clone(),
                payload.clone(),
                Duration::from_secs(5),
            )
            .await
        {
            Ok(reply) => return reply,
            Err(
                error @ (kxed_fabric::AskError::PeerDead
                | kxed_fabric::AskError::Busy
                | kxed_fabric::AskError::Overloaded
                | kxed_fabric::AskError::NoRoute),
            ) => last = format!("{error:?}"),
            Err(error) => panic!("owner answered with an unexpected failure: {error:?}"),
        }
        tokio::time::sleep(Duration::from_millis(50)).await;
    }
    panic!("owner never answered within 30s, last mesh error was {last}");
}

pub(crate) async fn start_app(
    config: ConfigLoader,
    plugin: kxed::plugins::livecell::LivecellPlugin,
) -> Running {
    App::new()
        .config(config)
        .http_bind("127.0.0.1:0".parse().unwrap())
        .plugin(plugin)
        .start()
        .await
        .unwrap()
}

/// 接入节点按自己的成员视图归址：只等 peer 一侧收敛时，app 仍可能把 peer 的 tag 判成 Unsettled。
pub(crate) async fn wait_convergence(peer: &FabricHandle, running: &Running) {
    let app = running.state::<FabricHandle>().expect("app fabric");
    let converged = |handle: &FabricHandle| {
        handle.live_nodes().len() == 2 && handle.placement_agreement().holds()
    };
    let deadline = tokio::time::Instant::now() + kxed_core::testing::EVENT_LIMIT;
    loop {
        if converged(peer) && converged(&app) {
            return;
        }
        assert!(
            tokio::time::Instant::now() < deadline,
            "cluster did not converge"
        );
        tokio::time::sleep(Duration::from_millis(50)).await;
    }
}
