#![cfg(feature = "livewire")]

// 复用 S5 的 harness；本测试只用其中一部分，未用到的助手会触发 dead_code。
#[allow(dead_code)]
#[path = "livewire_forward/support.rs"]
mod support;

use futures_util::{SinkExt, StreamExt};
use kxed::plugins::livewire::{
    ComponentEvent, ComponentFuture, EventContext, Html, LiveComponent, LivewirePlugin,
    MountContext, RenderContext,
};
use kxed_fabric::{
    AskHandlerError, Dest, EnvelopeParts, FabricConfig, FabricHandle, InboundMode, MailboxHandler,
    NodeCapabilities, NodeId, ReplyParts, KIND_LIVEWIRE,
};
use serde_json::{json, Value};
use std::future::Future;
use std::pin::Pin;
use std::sync::{Arc, Mutex};
use std::time::Duration;
use tokio_tungstenite::tungstenite::Message;

use support::{config_with, peer_tag, wait_convergence};

/// 脚本化 owner：用真实 ServerMessage JSON 回答代理握手与消息，记录 op
/// 次数与握手携带的回推通道号，供测试断言与手动回推。
struct WsOwner {
    seen: Mutex<Vec<&'static str>>,
    channel: Mutex<Option<u64>>,
}

impl WsOwner {
    fn new() -> Arc<Self> {
        Arc::new(Self {
            seen: Mutex::new(Vec::new()),
            channel: Mutex::new(None),
        })
    }

    fn count(&self, op: &str) -> usize {
        self.seen
            .lock()
            .unwrap()
            .iter()
            .filter(|seen| **seen == op)
            .count()
    }

    fn channel(&self) -> Option<u64> {
        *self.channel.lock().unwrap()
    }

    async fn wait_for(&self, op: &str, minimum: usize) {
        let deadline = tokio::time::Instant::now() + Duration::from_secs(10);
        while self.count(op) < minimum {
            assert!(
                tokio::time::Instant::now() < deadline,
                "owner never saw {op}"
            );
            tokio::time::sleep(Duration::from_millis(50)).await;
        }
    }
}

fn reply(metadata: &'static str, body: Value) -> ReplyParts {
    let metadata = bytes::Bytes::from_static(metadata.as_bytes());
    ReplyParts::segmented(metadata, bytes::Bytes::from(body.to_string())).expect("owner reply")
}

fn owner_frame(request: &[u8], revision: u64) -> Value {
    // ask payload 是浏览器原始帧：owner 从中取 page 与 event_id 回显。
    let frame: Value = serde_json::from_slice(request).expect("client frame");
    json!({
        "version": 1,
        "page": frame["page"],
        "event_id": frame["event_id"],
        "revision": revision,
        "effects": [],
    })
}

impl MailboxHandler for WsOwner {
    fn on_tell(&self, _env: kxed_fabric::Envelope) {}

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
        _env: kxed_fabric::Envelope,
    ) -> Pin<Box<dyn Future<Output = Result<bytes::Bytes, AskHandlerError>> + Send>> {
        Box::pin(async { Err(AskHandlerError::TooLarge) })
    }

    fn on_ask_parts(
        &self,
        parts: EnvelopeParts,
    ) -> Pin<Box<dyn Future<Output = Result<ReplyParts, AskHandlerError>> + Send>> {
        const META_OK: &str = r#"{"Inline":{"http_status":200,"session":null}}"#;
        let header: Value = serde_json::from_slice(parts.metadata()).expect("LwHeader JSON");
        let op = header["op"].as_str().unwrap_or_default().to_string();
        let channel = header["channel"].as_u64().unwrap_or_default();
        let payload = parts.envelope().payload.clone();
        match op.as_str() {
            "Connect" => {
                *self.channel.lock().unwrap() = Some(channel);
                self.seen.lock().unwrap().push("Connect");
                let body = owner_frame(&payload, 7);
                Box::pin(async move { Ok(reply(META_OK, body)) })
            }
            "Message" => {
                self.seen.lock().unwrap().push("Message");
                let body = owner_frame(&payload, 8);
                Box::pin(async move { Ok(reply(META_OK, body)) })
            }
            "Detach" => {
                self.seen.lock().unwrap().push("Detach");
                Box::pin(async move { Ok(reply(META_OK, json!(null))) })
            }
            _ => Box::pin(async move { Ok(reply(META_OK, json!(null))) }),
        }
    }

    fn route_tell_parts(&self, parts: EnvelopeParts) -> Result<(), kxed_fabric::Reject> {
        // mesh 控制帧不带 metadata：解析失败的一律忽略。
        let Ok(header) = serde_json::from_slice::<Value>(parts.metadata()) else {
            return Ok(());
        };
        match header["op"].as_str() {
            Some("Message") if parts.envelope().payload.is_empty() => {
                self.seen.lock().unwrap().push("Keepalive");
            }
            Some("Detach") => self.seen.lock().unwrap().push("Detach"),
            _ => {}
        }
        Ok(())
    }
}

async fn ws_peer_fabric(node: u128, owner: Arc<WsOwner>) -> FabricHandle {
    let cluster_addr = support::reserve_loopback_port();
    let gossip_addr = support::reserve_loopback_port();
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
    };
    FabricHandle::boot(config, owner).await.expect("peer boot")
}

struct ForwardPage;

impl LiveComponent for ForwardPage {
    fn mount<'a>(&'a mut self, _context: &'a mut MountContext<'_>) -> ComponentFuture<'a> {
        Box::pin(async { Ok(()) })
    }

    fn event<'a>(
        &'a mut self,
        _event: ComponentEvent,
        _context: &'a mut EventContext<'_>,
    ) -> ComponentFuture<'a> {
        Box::pin(async { Ok(()) })
    }

    fn render(&self, _context: RenderContext<'_>) -> Html {
        Html::text("forward-marker")
    }
}

fn plugin() -> LivewirePlugin {
    LivewirePlugin::new()
        .page("/forward", || ForwardPage)
        .unwrap()
}

type WsSocket =
    tokio_tungstenite::WebSocketStream<tokio_tungstenite::MaybeTlsStream<tokio::net::TcpStream>>;

async fn ws_send(socket: &mut WsSocket, frame: &Value) {
    socket
        .send(Message::Text(frame.to_string().into()))
        .await
        .expect("send frame");
}

async fn ws_next(socket: &mut WsSocket) -> Option<Value> {
    match tokio::time::timeout(Duration::from_secs(10), socket.next())
        .await
        .expect("frame before timeout")
        .expect("socket open")
        .expect("frame ok")
    {
        Message::Text(text) => Some(serde_json::from_str(text.as_str()).expect("JSON frame")),
        _ => None,
    }
}

fn event_frame(page: &str, event_id: &str) -> Value {
    let mut frame = connect_frame(page);
    frame["kind"] = json!("event");
    frame["event_id"] = json!(event_id);
    frame["target"] = json!("noop");
    frame["calls"] = json!([{"method": "noop", "params": [], "metadata": {}}]);
    frame
}

fn connect_frame(page: &str) -> Value {
    json!({
        "version": 1,
        "connection": "conn-proxy",
        "page": page,
        "csrf": "csrf-proxy",
        "revision": 0,
        "event_id": "ws-c1",
        "kind": "connect",
        "target": "connect",
        "payload": {},
        "updates": [],
        "calls": [],
    })
}

#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn n1_websocket_stays_on_the_local_path() {
    let running = support::start_app(config_with(&[]), plugin()).await;
    let (token, connection, csrf, _) = support::mount_page(running.http).await;
    assert_eq!(token.len(), 32, "N=1 token stays 32 hex");

    let (mut socket, _) =
        tokio_tungstenite::connect_async(format!("ws://{}/_livewire", running.http))
            .await
            .expect("WebSocket upgrade");
    let mut local_connect = connect_frame(&token);
    local_connect["connection"] = json!(connection);
    local_connect["csrf"] = json!(csrf);
    ws_send(&mut socket, &local_connect).await;
    let handshake = ws_next(&mut socket).await.expect("local handshake");
    assert_eq!(handshake["event_id"], "ws-c1");
    assert_eq!(handshake["revision"], 0);

    let mut event = event_frame(&token, "ws-e1");
    event["connection"] = json!(connection);
    event["csrf"] = json!(csrf);
    ws_send(&mut socket, &event).await;
    let response = ws_next(&mut socket).await.expect("local response");
    assert_eq!(response["event_id"], "ws-e1");
    assert_eq!(response["revision"], 1);
    socket.close(None).await.expect("close");

    let metrics = support::get_metrics(running.http).await;
    assert_eq!(
        support::metric_value(&metrics, "kxed_livewire_locate_total{result=\"foreign\"}"),
        Some(0),
        "forward 关闭时 WS 不做任何归址"
    );
    running.shutdown().await.unwrap();
}

#[tokio::test(flavor = "multi_thread", worker_threads = 4)]
async fn foreign_websocket_is_proxied_to_the_owner_and_pushes_return() {
    let owner = WsOwner::new();
    let peer = ws_peer_fabric(0xCAFE, owner.clone()).await;
    let seed = peer.gossip_advertise().unwrap().to_string();
    let running = support::start_app(
        config_with(&[
            ("fabric.seeds", json!([seed])),
            ("fabric.placement.quorum", json!(2)),
            ("livewire.forward.connection_ttl", json!("5s")),
        ]),
        plugin(),
    )
    .await;
    wait_convergence(&peer).await;
    let app_node = *peer
        .live_nodes()
        .iter()
        .find(|node| **node != peer.local_id())
        .expect("app node visible");
    let foreign = format!("{}0123456789abcdef0123456789abcdef", peer_tag(&peer));

    // 握手经 mesh 代理到 owner：owner 收到 Connect，浏览器拿到 owner 的帧。
    let (mut socket, _) =
        tokio_tungstenite::connect_async(format!("ws://{}/_livewire", running.http))
            .await
            .expect("WebSocket upgrade");
    ws_send(&mut socket, &connect_frame(&foreign)).await;
    owner.wait_for("Connect", 1).await;
    let handshake = ws_next(&mut socket).await.expect("proxied handshake");
    assert_eq!(handshake["revision"], 7, "{}", handshake);
    assert_eq!(handshake["page"], foreign);

    // 浏览器帧同样经 mesh 代理：owner 处理并回传最终帧。
    ws_send(&mut socket, &event_frame(&foreign, "ws-e1")).await;
    owner.wait_for("Message", 1).await;
    let response = ws_next(&mut socket).await.expect("proxied response");
    assert_eq!(response["event_id"], "ws-e1");
    assert_eq!(response["revision"], 8, "{}", response);

    // owner 侧推送泵路径：以握手登记的通道号向接入节点回推一帧。
    let channel = owner
        .channel()
        .filter(|channel| *channel >= 1)
        .expect("channel >= 1 recorded at connect");
    let header = json!({
        "version": 1, "epoch": [1, 2, 3, 4, 5, 6, 7, 8],
        "op": "Message", "channel": channel, "subject": null, "tenant": null,
    });
    let push = json!({
        "version": 1, "page": foreign, "event_id": Value::Null, "revision": 9,
        "effects": [{"kind": "plugin:push"}],
    });
    peer.tell_segmented(
        Dest::Node(app_node),
        KIND_LIVEWIRE,
        bytes::Bytes::from(header.to_string()),
        bytes::Bytes::from(push.to_string()),
    )
    .expect("owner push tell accepted");
    let pushed = ws_next(&mut socket).await.expect("pushed frame");
    assert_eq!(pushed["effects"][0]["kind"], "plugin:push", "{}", pushed);

    // 浏览器空闲期间接入节点周期 keepalive，owner 侧 attachment 保持新鲜。
    owner.wait_for("Keepalive", 1).await;

    // 浏览器关闭后接入节点发 Detach，owner 侧解除 attachment。
    socket.close(None).await.expect("close");
    owner.wait_for("Detach", 1).await;
    running.shutdown().await.unwrap();
}
