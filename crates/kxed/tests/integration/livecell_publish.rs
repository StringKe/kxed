//! `LivecellRuntime::publish` 的进程级合同：N=1 时订阅页经自己的 WebSocket 收到 `info` 之后的整页渲染；
//! N>1 时只有消息过 mesh，接收节点在本机按本地 page 执行 `info` 并渲染，不回弹扇出。

use crate::support::{http, ws_send};
use futures_util::StreamExt;
use kxed::app::AppCtxAccess as _;
use kxed::config::ConfigLoader;
use kxed::plugins::livecell::{
    EventCtx, LiveComponent, LiveResult, LivecellPlugin, MountCtx, RenderCtx, RenderSink,
    TopicMessage,
};
use kxed::App;
use serde_json::{json, Value};
use std::future::Future;
use std::net::SocketAddr;
use std::pin::Pin;
use std::sync::{Arc, Mutex};
use std::time::Duration;
use tokio::net::TcpStream;
use tokio_tungstenite::{MaybeTlsStream, WebSocketStream};

type Ws = WebSocketStream<MaybeTlsStream<TcpStream>>;

const TOPIC: &str = "public:board";

struct Board {
    seen: Vec<i64>,
}

impl LiveComponent for Board {
    async fn mount(&mut self, ctx: &mut MountCtx<'_>) -> LiveResult {
        ctx.subscribe(TOPIC);
        Ok(())
    }

    async fn info(&mut self, message: &TopicMessage, _ctx: &mut EventCtx<'_>) -> LiveResult {
        self.seen.push(message.decode()?);
        Ok(())
    }

    fn render(&self, _ctx: RenderCtx<'_>, sink: &mut RenderSink<'_>) {
        sink.buf.push_text(&format!("board saw {:?}", self.seen));
    }
}

fn plugin() -> LivecellPlugin {
    LivecellPlugin::new()
        .page("/board", || Board { seen: Vec::new() })
        .unwrap()
}

fn config(overrides: &[(&str, Value)]) -> ConfigLoader {
    let mut loader = ConfigLoader::testing();
    let defaults = [
        ("tasks.storage.url", json!("sqlite::memory:")),
        ("fabric.allow_process_local", json!(["task_storage"])),
        ("fabric.cluster.bind", json!("127.0.0.1:0")),
        ("fabric.gossip.bind", json!("127.0.0.1:0")),
        ("server.http.bind", json!("127.0.0.1:0")),
        ("server.tcp.bind", json!("127.0.0.1:0")),
        ("server.udp.bind", json!("127.0.0.1:0")),
    ];
    for (path, value) in defaults.iter().chain(overrides) {
        loader = loader.with_override(path, value.clone()).unwrap();
    }
    loader
}

async fn start(overrides: &[(&str, Value)], plugin: LivecellPlugin) -> kxed::app::Running {
    App::new()
        .config(config(overrides))
        .http_bind("127.0.0.1:0".parse().unwrap())
        .plugin(plugin)
        .start()
        .await
        .unwrap()
}

fn attribute(html: &str, name: &str) -> String {
    let marker = format!("{name}=\"");
    let value = html.split_once(&marker).expect("attribute").1;
    value.split_once('"').expect("attribute end").0.to_string()
}

/// 首屏挂载并完成 WebSocket 握手，返回已消费握手回执的连接。
async fn open_board(addr: SocketAddr) -> Ws {
    let page = http(addr, "GET", "/board", None).await;
    assert_eq!(page.status, 200, "{}", page.body);
    let (mut socket, _) = tokio_tungstenite::connect_async(format!("ws://{addr}/_livecell"))
        .await
        .expect("WebSocket upgrade");
    let connect = json!({
        "version": 1,
        "connection": attribute(&page.body, "data-livecell-connection"),
        "page": attribute(&page.body, "data-livecell-page"),
        "csrf": attribute(&page.body, "data-livecell-csrf"),
        "revision": 0,
        "event_id": "connect-1",
        "kind": "connect",
        "target": "connect",
        "payload": {},
        "updates": [],
        "calls": [],
    });
    ws_send(&mut socket, &connect).await;
    next_frame(&mut socket).await;
    socket
}

async fn next_frame(socket: &mut Ws) -> Value {
    let frame = tokio::time::timeout(kxed_core::testing::EVENT_LIMIT, socket.next())
        .await
        .expect("frame before the deadline")
        .expect("socket open")
        .expect("frame read");
    serde_json::from_str(frame.to_text().unwrap()).unwrap()
}

async fn next_push(socket: &mut Ws) -> Value {
    loop {
        let frame = next_frame(socket).await;
        if frame["event_id"].is_null() {
            return frame;
        }
    }
}

#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn n1_publish_rerenders_the_subscribed_page_over_its_websocket() {
    let plugin = plugin();
    let runtime = plugin.runtime();
    let running = start(&[], plugin).await;
    let mut socket = open_board(running.http).await;

    assert_eq!(runtime.publish(TOPIC, "added", 7).await.unwrap(), 1);

    let push = next_push(&mut socket).await;
    assert_eq!(push["effects"][0]["kind"], "morph", "{push}");
    assert!(
        push["effects"][0]["html"]
            .as_str()
            .unwrap()
            .contains("board saw [7]"),
        "{push}"
    );
    assert_eq!(
        push["revision"], 0,
        "publish does not move the page revision: {push}"
    );
    running.shutdown().await.unwrap();
}

#[tokio::test(flavor = "multi_thread", worker_threads = 4)]
async fn cluster_publish_relays_the_message_and_not_rendered_html() {
    let plugin = plugin();
    let runtime = plugin.runtime();
    let peer = Peer::new();
    let (peer_fabric, running) = clustered(0xC0DE, peer.clone(), plugin).await;

    assert_eq!(runtime.publish(TOPIC, "added", 11).await.unwrap(), 0);

    let deadline = tokio::time::Instant::now() + kxed_core::testing::EVENT_LIMIT;
    let relayed = loop {
        if let Some(relayed) = peer
            .relays()
            .into_iter()
            .find(|body| body.contains("\"publish\""))
        {
            break relayed;
        }
        assert!(
            tokio::time::Instant::now() < deadline,
            "the publish relay never reached the peer"
        );
        tokio::time::sleep(Duration::from_millis(50)).await;
    };
    let body: Value = serde_json::from_str(&relayed).unwrap();
    assert_eq!(
        body,
        json!({"publish": {"topic": TOPIC, "name": "added", "payload": 11}})
    );
    running.shutdown().await.unwrap();
    drop(peer_fabric);
}

#[tokio::test(flavor = "multi_thread", worker_threads = 4)]
async fn a_relayed_message_runs_info_on_the_local_page_without_echo() {
    let peer = Peer::new();
    let (peer_fabric, running) = clustered(0xC0DE + 1, peer.clone(), plugin()).await;
    let mut socket = open_board(running.http).await;
    let app_node = *peer_fabric
        .live_nodes()
        .iter()
        .find(|node| **node != peer_fabric.local_id())
        .expect("app node visible from the peer");

    let header = r#"{"version":6,"epoch":[0,0,0,0,0,0,0,0],"op":"Relay","channel":0,"subject":null,"tenant":null,"auth_session":null}"#;
    let body = json!({"publish": {"topic": TOPIC, "name": "added", "payload": 5}});
    peer_fabric
        .tell_segmented(
            kxed_runtime::fabric::Dest::Node(app_node),
            kxed_runtime::fabric::KIND_PLUGIN_SESSION,
            bytes::Bytes::from(header),
            bytes::Bytes::from(serde_json::to_vec(&body).unwrap()),
        )
        .expect("relay tell accepted");

    let push = next_push(&mut socket).await;
    assert!(
        push["effects"][0]["html"]
            .as_str()
            .unwrap()
            .contains("board saw [5]"),
        "{push}"
    );
    tokio::time::sleep(Duration::from_millis(500)).await;
    assert!(
        peer.relays().is_empty(),
        "a relayed publish must not be fanned out again"
    );
    let metrics = http(running.http, "GET", "/metrics", None).await.body;
    assert!(
        metrics.contains("kxed_livecell_relay_total{target=\"topic\",outcome=\"delivered\"} 1"),
        "{metrics}"
    );
    running.shutdown().await.unwrap();
}

/// 一个脚本化 fabric peer 加本进程 app 组成两节点集群，等两侧都看到对方且放置面一致。
async fn clustered(
    node: u128,
    peer: Arc<Peer>,
    plugin: LivecellPlugin,
) -> (kxed_runtime::fabric::FabricHandle, kxed::app::Running) {
    let addr: SocketAddr = "127.0.0.1:0".parse().unwrap();
    let peer_fabric = kxed_runtime::fabric::FabricHandle::boot(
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
            retire_timeout: Duration::from_secs(3),
            psk: None,
            explicit_identity: true,
            detector: Default::default(),
            ..kxed_runtime::fabric::FabricSettings::standalone_default()
        },
        peer,
    )
    .await
    .expect("peer boot");
    let seed = peer_fabric.gossip_advertise().unwrap().to_string();
    let overrides = [
        ("fabric.cluster.id", json!(crate::support::cluster_id())),
        ("fabric.seeds", json!([seed])),
        ("fabric.placement.quorum", json!(2)),
    ];
    let running = start(&overrides, plugin).await;
    let app_fabric = running
        .state::<kxed_runtime::fabric::FabricHandle>()
        .expect("app fabric")
        .as_ref()
        .clone();
    let deadline = tokio::time::Instant::now() + kxed_core::testing::EVENT_LIMIT;
    let converged = |handle: &kxed_runtime::fabric::FabricHandle| {
        handle.live_nodes().len() == 2 && handle.placement_agreement().holds()
    };
    while !(converged(&peer_fabric) && converged(&app_fabric)) {
        assert!(
            tokio::time::Instant::now() < deadline,
            "cluster did not converge"
        );
        tokio::time::sleep(Duration::from_millis(50)).await;
    }
    (peer_fabric, running)
}

/// 记下收到的 Relay tell 载荷；其余 op 与 ask 一律不处理。
struct Peer {
    relays: Mutex<Vec<String>>,
}

impl Peer {
    fn new() -> Arc<Self> {
        Arc::new(Self {
            relays: Mutex::new(Vec::new()),
        })
    }

    fn relays(&self) -> Vec<String> {
        self.relays.lock().unwrap().clone()
    }
}

impl kxed_runtime::fabric::MailboxHandler for Peer {
    fn on_tell(&self, _env: kxed_runtime::fabric::Envelope) {}

    fn admit_parts(
        &self,
        _mode: kxed_runtime::fabric::InboundMode,
        _parts: &kxed_runtime::fabric::EnvelopeParts,
    ) -> Result<(), kxed_runtime::fabric::Reject> {
        Ok(())
    }

    fn admit_envelope_parts(
        &self,
        _mode: kxed_runtime::fabric::InboundMode,
        _parts: &mut kxed_runtime::fabric::EnvelopeParts,
    ) -> Result<(), kxed_runtime::fabric::Reject> {
        Ok(())
    }

    fn route_tell_parts(
        &self,
        parts: kxed_runtime::fabric::EnvelopeParts,
    ) -> Result<(), kxed_runtime::fabric::Reject> {
        if String::from_utf8_lossy(parts.metadata()).contains("\"Relay\"") {
            let payload = String::from_utf8_lossy(parts.envelope().payload.as_ref()).into_owned();
            self.relays.lock().unwrap().push(payload);
        }
        Ok(())
    }

    fn on_ask(
        &self,
        _env: kxed_runtime::fabric::Envelope,
    ) -> Pin<
        Box<
            dyn Future<Output = Result<bytes::Bytes, kxed_runtime::fabric::AskHandlerError>> + Send,
        >,
    > {
        Box::pin(async { Err(kxed_runtime::fabric::AskHandlerError::TooLarge) })
    }
}
