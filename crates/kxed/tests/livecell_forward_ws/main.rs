#![cfg(feature = "livecell")]

// 复用 S5 的 harness；本测试只用其中一部分，未用到的助手会触发 dead_code。
#[allow(dead_code)]
#[path = "../livecell_forward/support.rs"]
mod support;

mod owner;

use futures_util::{SinkExt, StreamExt};
use kxed::plugins::livecell::{
    ComponentEvent, ComponentFuture, EventContext, Html, LiveComponent, LivecellPlugin,
    MountContext, RenderContext,
};
use kxed_fabric::{Dest, KIND_PLUGIN_SESSION};
use owner::{ws_peer_fabric, WsOwner};
use serde_json::{json, Value};
use std::time::Duration;
use tokio_tungstenite::tungstenite::Message;

use support::{config_with, peer_tag, wait_convergence};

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

fn plugin() -> LivecellPlugin {
    LivecellPlugin::new()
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

/// 短窗口内没有任何帧到达即认为投递被丢弃：代理会话没有其它周期性出站帧。
async fn ws_idle(socket: &mut WsSocket) -> bool {
    tokio::time::timeout(Duration::from_millis(500), socket.next())
        .await
        .is_err()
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
        tokio_tungstenite::connect_async(format!("ws://{}/_livecell", running.http))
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
        support::metric_value(&metrics, "kxed_livecell_locate_total{result=\"foreign\"}"),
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
            ("livecell.forward.connection_ttl", json!("5s")),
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
        tokio_tungstenite::connect_async(format!("ws://{}/_livecell", running.http))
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

    let channel = owner.channel().filter(|c| *c >= 1).expect("channel >= 1");
    let push = json!({
        "version": 1, "page": foreign, "event_id": Value::Null, "revision": 9,
        "effects": [{"kind": "plugin:push"}],
    });
    let send_push = |epoch: Value| {
        let header = json!({
            "version": 4, "epoch": epoch,
            "op": "Message", "channel": channel, "subject": null, "tenant": null, "auth_session": null,
        });
        peer.tell_segmented(
            Dest::Node(app_node),
            KIND_PLUGIN_SESSION,
            bytes::Bytes::from(header.to_string()),
            bytes::Bytes::from(push.to_string()),
        )
        .expect("owner push tell accepted");
    };
    // 通道号在接入节点重启后从 1 重新分配：不带本进程 epoch 的回推必须被丢弃，
    // 否则旧 attachment 的整份渲染会投给新连上的浏览器。
    send_push(json!([1, 2, 3, 4, 5, 6, 7, 8]));
    assert!(
        ws_idle(&mut socket).await,
        "a push carrying a foreign epoch must never reach the browser"
    );
    send_push(owner.epoch());
    let pushed = ws_next(&mut socket).await.expect("pushed frame");
    assert_eq!(pushed["effects"][0]["kind"], "plugin:push", "{}", pushed);

    // 浏览器空闲期间接入节点周期 keepalive，owner 侧 attachment 保持新鲜。
    owner.wait_for("Keepalive", 1).await;

    // 浏览器关闭后接入节点发 Detach，owner 侧解除 attachment。
    socket.close(None).await.expect("close");
    owner.wait_for("Detach", 1).await;
    running.shutdown().await.unwrap();
}

/// 握手 ask 在接入节点超时时 owner 可能已 attach 并起了推送泵：接入节点放弃握手的同时必须补发 Detach。
#[tokio::test(flavor = "multi_thread", worker_threads = 4)]
async fn a_timed_out_proxy_handshake_still_detaches_on_the_owner() {
    let owner = WsOwner::new();
    owner.delay_connect(Duration::from_secs(2));
    let peer = ws_peer_fabric(0xBEEF, owner.clone()).await;
    let seed = peer.gossip_advertise().unwrap().to_string();
    let running = support::start_app(
        config_with(&[
            ("fabric.seeds", json!([seed])),
            ("fabric.placement.quorum", json!(2)),
            ("livecell.forward.timeout", json!("300ms")),
        ]),
        plugin(),
    )
    .await;
    wait_convergence(&peer).await;
    let foreign = format!("{}0123456789abcdef0123456789abcdef", peer_tag(&peer));
    let (mut socket, _) =
        tokio_tungstenite::connect_async(format!("ws://{}/_livecell", running.http))
            .await
            .expect("WebSocket upgrade");
    ws_send(&mut socket, &connect_frame(&foreign)).await;
    owner.wait_for("Connect", 1).await;
    owner.wait_for("Detach", 1).await;
    running.shutdown().await.unwrap();
}
