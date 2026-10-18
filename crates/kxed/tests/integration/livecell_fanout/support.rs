//! livecell_fanout 集成测试的共享 harness：脚本化 fabric peer、裸 HTTP 客户端、
//! WS 连接与 metrics 读取。

#![cfg(feature = "livecell")]

use kxed::{app::Running, config::ConfigLoader, App};
use serde_json::{json, Value};
use std::future::Future;
use std::net::SocketAddr;
use std::pin::Pin;
use std::sync::{Arc, Mutex};
use std::time::Duration;
use tokio::net::TcpStream;
use tokio_tungstenite::{MaybeTlsStream, WebSocketStream};

pub(crate) type Ws = WebSocketStream<MaybeTlsStream<TcpStream>>;

use crate::support as raw_support;

pub(crate) struct HttpResponse {
    pub(crate) status: u16,
    pub(crate) headers: String,
    pub(crate) body: String,
}

pub(crate) async fn http(
    addr: SocketAddr,
    method: &str,
    path: &str,
    body: Option<&str>,
) -> HttpResponse {
    let raw = raw_support::http(addr, method, path, body).await;
    HttpResponse {
        status: raw.status,
        headers: raw.headers,
        body: raw.body,
    }
}

pub(crate) async fn ws_send(socket: &mut Ws, message: &Value) {
    raw_support::ws_send(socket, message).await;
}

pub(crate) struct Mounted {
    pub(crate) page: String,
    pub(crate) connection: String,
    pub(crate) csrf: String,
}

impl Mounted {
    pub(crate) fn parse(html: &str) -> Self {
        Self {
            page: attribute(html, "data-livecell-page"),
            connection: attribute(html, "data-livecell-connection"),
            csrf: attribute(html, "data-livecell-csrf"),
        }
    }
}

pub(crate) fn config_with(overrides: &[(&str, Value)]) -> ConfigLoader {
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

pub(crate) async fn boot_peer(node: u128, handler: Arc<ScriptedPeer>) -> kxed_fabric::FabricHandle {
    // 端口交给内核在 bind 时选：先预留再 bind 会在两步之间留一个窗口，
    // 并行用例可能抢到同一个号，boot 随机以 AddrInUse 失败。
    let addr: std::net::SocketAddr = "127.0.0.1:0".parse().unwrap();
    kxed_fabric::FabricHandle::boot(
        kxed_fabric::FabricSettings {
            node_id: kxed_fabric::NodeId(node),
            generation: 1,
            cluster_id: crate::support::cluster_id(),
            capabilities: kxed_fabric::NodeCapabilities::PUBLIC_CONNECTIONS,
            cluster_bind: addr,
            gossip_bind: addr,
            cluster_advertise: addr,
            gossip_advertise: addr,
            seeds: vec![],
            placement_quorum: 1,
            retire_timeout: std::time::Duration::from_secs(3),
            psk: None,
            explicit_identity: true,
            detector: Default::default(),
        },
        handler,
    )
    .await
    .expect("peer boot")
}

pub(crate) fn peer_tag(peer: &kxed_fabric::FabricHandle) -> String {
    let tag = kxed_fabric::placement::pinned_tag(peer.local_id(), peer.local_generation());
    tag.iter().map(|byte| format!("{byte:02x}")).collect()
}

pub(crate) async fn wait_convergence(
    peer: &kxed_fabric::FabricHandle,
    app: &kxed_fabric::FabricHandle,
) {
    let deadline = tokio::time::Instant::now() + kxed_core::testing::EVENT_LIMIT;
    let converged = |handle: &kxed_fabric::FabricHandle| {
        handle.live_nodes().len() == 2 && handle.placement_agreement().holds()
    };
    while !(converged(peer) && converged(app)) {
        assert!(
            tokio::time::Instant::now() < deadline,
            "cluster did not converge"
        );
        tokio::time::sleep(Duration::from_millis(50)).await;
    }
}

pub(crate) fn app_node(peer: &kxed_fabric::FabricHandle) -> kxed_fabric::NodeId {
    *peer
        .live_nodes()
        .iter()
        .find(|node| **node != peer.local_id())
        .expect("app node visible from peer")
}

pub(crate) fn metric_value(metrics: &str, line_prefix: &str) -> Option<u64> {
    metrics
        .lines()
        .find(|line| line.starts_with(line_prefix))
        .and_then(|line| line.rsplit(' ').next().and_then(|value| value.parse().ok()))
}

fn session_token(headers: &str) -> String {
    let marker = "set-cookie: kxed_livecell_session=";
    let value = headers.split_once(marker).expect("session cookie").1;
    value.split(';').next().unwrap().trim().to_string()
}

pub(crate) fn attribute(html: &str, name: &str) -> String {
    let marker = format!("{name}=\"");
    let value = html.split_once(&marker).expect("attribute").1;
    value.split_once('"').expect("attribute end").0.to_string()
}

pub(crate) async fn mount_page(addr: SocketAddr) -> (Mounted, String) {
    let page = http(addr, "GET", "/fanout", None).await;
    assert_eq!(page.status, 200, "{}", page.body);
    let session = session_token(&page.headers);
    (Mounted::parse(&page.body), session)
}

pub(crate) async fn connect_ws(addr: SocketAddr, mounted: &Mounted) -> Ws {
    let (mut socket, _) = tokio_tungstenite::connect_async(format!("ws://{addr}/_livecell"))
        .await
        .expect("WebSocket upgrade");
    let connect = json!({
        "version": 1,
        "connection": mounted.connection,
        "page": mounted.page,
        "csrf": mounted.csrf,
        "revision": 0,
        "event_id": "connect-1",
        "kind": "connect",
        "target": "connect",
        "payload": {},
        "updates": [],
        "calls": [],
    });
    ws_send(&mut socket, &connect).await;
    // connect ack 必须先被消费：它是后续推送帧流里的第一帧。
    use futures_util::StreamExt;
    let deadline = tokio::time::Instant::now() + kxed_core::testing::EVENT_LIMIT;
    tokio::time::timeout_at(deadline, socket.next())
        .await
        .expect("connect ack before deadline")
        .expect("socket open")
        .expect("ack frame read");
    socket
}

pub(crate) async fn next_push(socket: &mut Ws) -> Value {
    use futures_util::StreamExt;
    let deadline = tokio::time::Instant::now() + kxed_core::testing::EVENT_LIMIT;
    loop {
        let frame = tokio::time::timeout_at(deadline, socket.next())
            .await
            .expect("push frame before deadline")
            .expect("socket open")
            .expect("frame read");
        let value: Value = serde_json::from_str(frame.to_text().unwrap()).unwrap();
        if value["event_id"].is_null() {
            return value;
        }
    }
}

/// 脚本化 peer：记录收到的 tell op 与载荷片段，Notify/Action ask 回罐头 NotificationRecord，
/// 载荷含 `overflow` 时回 owner 侧 ResourceLimit 的失败回复。
pub(crate) struct ScriptedPeer {
    pub(crate) tells: Mutex<Vec<String>>,
    pub(crate) asks: Mutex<Vec<String>>,
}

impl ScriptedPeer {
    pub(crate) fn new() -> Arc<Self> {
        Arc::new(Self {
            tells: Mutex::new(Vec::new()),
            asks: Mutex::new(Vec::new()),
        })
    }

    pub(crate) fn tell_ops(&self) -> Vec<String> {
        self.tells
            .lock()
            .unwrap()
            .iter()
            .map(|entry| entry.split(':').next().unwrap().to_string())
            .collect()
    }
}

impl kxed_fabric::MailboxHandler for ScriptedPeer {
    fn on_tell(&self, _env: kxed_fabric::Envelope) {}

    fn admit_parts(
        &self,
        _mode: kxed_fabric::InboundMode,
        _parts: &kxed_fabric::EnvelopeParts,
    ) -> Result<(), kxed_fabric::Reject> {
        Ok(())
    }

    // 默认实现对非空 metadata 一律 NoRoute；Relay/Notify 帧带 LcHeader，
    // 必须显式放行，等价于 mailbox router 的 parts 表。
    fn admit_envelope_parts(
        &self,
        _mode: kxed_fabric::InboundMode,
        _parts: &mut kxed_fabric::EnvelopeParts,
    ) -> Result<(), kxed_fabric::Reject> {
        Ok(())
    }

    fn route_tell_parts(
        &self,
        parts: kxed_fabric::EnvelopeParts,
    ) -> Result<(), kxed_fabric::Reject> {
        let header = String::from_utf8_lossy(parts.metadata()).into_owned();
        let op = if header.contains("\"NotificationAction\"") {
            "NotificationAction"
        } else if header.contains("\"Notify\"") {
            "Notify"
        } else if header.contains("\"Relay\"") {
            "Relay"
        } else {
            "Other"
        };
        let payload = String::from_utf8_lossy(parts.envelope().payload.as_ref());
        let snippet: String = payload.chars().take(80).collect();
        let kind = parts.envelope().kind;
        self.tells
            .lock()
            .unwrap()
            .push(format!("{op}:kind={kind}:{snippet}"));
        Ok(())
    }

    fn on_ask(
        &self,
        _env: kxed_fabric::Envelope,
    ) -> Pin<Box<dyn Future<Output = Result<bytes::Bytes, kxed_fabric::AskHandlerError>> + Send>>
    {
        Box::pin(async { Err(kxed_fabric::AskHandlerError::TooLarge) })
    }

    fn on_ask_parts(
        &self,
        parts: kxed_fabric::EnvelopeParts,
    ) -> Pin<
        Box<
            dyn Future<Output = Result<kxed_fabric::ReplyParts, kxed_fabric::AskHandlerError>>
                + Send,
        >,
    > {
        let header = String::from_utf8_lossy(parts.metadata()).into_owned();
        let known = if header.contains("\"NotificationAction\"") {
            Some("notification_action")
        } else if header.contains("\"Notify\"") {
            Some("notify")
        } else {
            None
        };
        if let Some(op) = known {
            self.asks.lock().unwrap().push(op.to_string());
        }
        let overflow =
            String::from_utf8_lossy(parts.envelope().payload.as_ref()).contains("overflow");
        let (reply, body): (&'static [u8], &'static [u8]) = match known {
            Some(_) if overflow => (
                br#"{"Inline":{"http_status":413,"session":null}}"#,
                br#"{"error":"livecell html bytes exceeds the limit of 8192","failure":{"kind":"resource_limit","resource":"html bytes","limit":8192}}"#,
            ),
            Some(_) => (
                br#"{"Inline":{"http_status":200,"session":null}}"#,
                br#"{"id":"canned-notification","level":"success","message":"from-owner","read":false}"#,
            ),
            None => (br#"{"Inline":{"http_status":200,"session":null}}"#, b"{}"),
        };
        Box::pin(async move {
            kxed_fabric::ReplyParts::segmented(
                bytes::Bytes::from_static(reply),
                bytes::Bytes::from_static(body),
            )
        })
    }
}
