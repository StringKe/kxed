//! livecell_fanout 集成测试的共享夹具：脚本化 fabric peer、裸 HTTP 客户端、WS 连接与 metrics 读取。

#![cfg(feature = "livecell")]

pub(crate) use super::peer_support::ScriptedPeer;
use crate::support as raw_support;
use kxed::{app::Running, config::ConfigLoader, App};
use serde_json::{json, Value};
use std::net::SocketAddr;
use std::sync::Arc;
use std::time::Duration;
use tokio::net::TcpStream;
use tokio_tungstenite::{tungstenite::Message, MaybeTlsStream, WebSocketStream};

pub(crate) type Ws = WebSocketStream<MaybeTlsStream<TcpStream>>;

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

pub(crate) async fn boot_peer(
    node: u128,
    handler: Arc<ScriptedPeer>,
) -> kxed_runtime::fabric::FabricHandle {
    let addr: std::net::SocketAddr = "127.0.0.1:0".parse().unwrap();
    kxed_runtime::fabric::FabricHandle::boot(
        kxed_runtime::fabric::FabricSettings {
            node_id: kxed_runtime::fabric::NodeId(node),
            generation: 1,
            cluster_id: crate::support::cluster_id(),
            capabilities: kxed_runtime::fabric::ProcessCapabilities::PUBLIC_CONNECTIONS,
            cluster_bind: addr,
            gossip_bind: addr,
            cluster_advertise: addr,
            gossip_advertise: addr,
            seeds: vec![],
            placement_quorum: 1,
            retire_timeout: std::time::Duration::from_secs(3),
            psk: None,
            explicit_identity: true,
            ..kxed_runtime::fabric::FabricSettings::standalone_default()
        },
        handler,
    )
    .await
    .expect("peer boot")
}

pub(crate) fn peer_tag(peer: &kxed_runtime::fabric::FabricHandle) -> String {
    let tag = kxed_runtime::fabric::placement::pinned_tag(peer.local_id(), peer.local_generation());
    tag.iter().map(|byte| format!("{byte:02x}")).collect()
}

pub(crate) async fn wait_convergence(
    peer: &kxed_runtime::fabric::FabricHandle,
    app: &kxed_runtime::fabric::FabricHandle,
) {
    let deadline = tokio::time::Instant::now() + kxed_core::testing::EVENT_LIMIT;
    let converged = |handle: &kxed_runtime::fabric::FabricHandle| {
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

pub(crate) fn app_node(peer: &kxed_runtime::fabric::FabricHandle) -> kxed_runtime::fabric::NodeId {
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
    // connect ack 是推送帧流的首帧，须先消费。
    use futures_util::StreamExt;
    let deadline = tokio::time::Instant::now() + kxed_core::testing::EVENT_LIMIT;
    loop {
        let frame = tokio::time::timeout_at(deadline, socket.next())
            .await
            .expect("connect ack before deadline")
            .expect("socket open")
            .expect("ack frame read");
        if push_text(frame).is_some() {
            break;
        }
    }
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
        let Some(value) = push_text(frame) else {
            continue;
        };
        if value["event_id"].is_null() || !value["error"].is_null() {
            return value;
        }
    }
}

fn push_text(frame: Message) -> Option<Value> {
    let text = match frame {
        Message::Text(text) => text.to_string(),
        Message::Binary(bytes) => String::from_utf8(bytes.to_vec()).ok()?,
        _ => return None,
    };
    Some(serde_json::from_str(&text).expect("push frame JSON"))
}
