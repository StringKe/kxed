//! `delivery = reliable` 的订阅：序号随帧、断线按 `resume_from` 补发、没有插件时启动失败。
//! 单独一个测试二进制：订阅经 inventory 全局注册，和别的集成测试同进程会让它们的启动也要求 ReliablePush。
#![cfg(feature = "reliable-push")]

use futures_util::{SinkExt, StreamExt};
use kxed::config::ConfigLoader;
use kxed::plugins::reliable_push::ReliablePushPlugin;
use kxed::prelude::*;
use serde::{Deserialize, Serialize};
use serde_json::{json, Value};
use std::net::SocketAddr;
use tokio_tungstenite::tungstenite::client::IntoClientRequest;
use tokio_tungstenite::tungstenite::http::HeaderValue;
use tokio_tungstenite::tungstenite::Message;

/// loopback 临时端口与内存 SQLite Task 存储，不读工作目录的配置文件与进程环境变量。
fn config() -> ConfigLoader {
    ConfigLoader::testing()
        .with_override("fabric.cluster.bind", "127.0.0.1:0")
        .and_then(|loader| loader.with_override("fabric.gossip.bind", "127.0.0.1:0"))
        .and_then(|loader| loader.with_override("server.http.bind", "127.0.0.1:0"))
        .and_then(|loader| loader.with_override("server.tcp.bind", "127.0.0.1:0"))
        .and_then(|loader| loader.with_override("server.udp.bind", "127.0.0.1:0"))
        .and_then(|loader| loader.with_override("tasks.storage.url", "sqlite::memory:"))
        .expect("ephemeral config overrides")
}

#[derive(Debug, Clone, Serialize, Deserialize, utoipa::ToSchema)]
pub struct Said {
    pub text: String,
}

#[derive(Debug, Serialize, Deserialize, garde::Validate, utoipa::ToSchema)]
pub struct RoomInput {
    #[garde(length(chars, min = 1, max = 8))]
    pub id: String,
}

#[mutation(name = "rp_it.say", public)]
async fn say(ctx: &AppCtx) -> Result<(), AppErr> {
    ctx.publish::<Said>(
        "1",
        Said {
            text: "hi".to_owned(),
        },
    )
    .await?;
    Ok(())
}

#[subscription(name = "rp_it.room", topic = "rp.{id}", emits = Said, delivery = "reliable", public)]
async fn room(_ctx: &AppCtx, _input: RoomInput) -> Result<Streamed<Said>, AppErr> {
    Ok(Streamed::new(futures_util::stream::pending()))
}

struct Client {
    socket: tokio_tungstenite::WebSocketStream<
        tokio_tungstenite::MaybeTlsStream<tokio::net::TcpStream>,
    >,
    corr: u64,
}

impl Client {
    async fn connect(addr: SocketAddr) -> Self {
        let mut request = format!("ws://{addr}/_rpc/ws")
            .into_client_request()
            .unwrap();
        request.headers_mut().insert(
            "sec-websocket-protocol",
            HeaderValue::from_static("kxed-rpc"),
        );
        let (socket, _) = tokio_tungstenite::connect_async(request)
            .await
            .expect("WebSocket upgrade");
        Self { socket, corr: 1 }
    }

    async fn send(&mut self, frame: Value) {
        self.socket
            .send(Message::Text(frame.to_string().into()))
            .await
            .unwrap();
    }

    async fn call(&mut self, name: &str, input: Value) -> u64 {
        let corr = self.corr;
        self.corr += 1;
        self.send(json!({ "corr": corr, "kind": "call", "name": name, "input": input }))
            .await;
        corr
    }

    async fn next(&mut self) -> Value {
        let Some(Ok(Message::Text(text))) = self.socket.next().await else {
            panic!("the WebSocket closed");
        };
        serde_json::from_str(&text).unwrap()
    }
}

#[kxed::tokio::test(flavor = "multi_thread")]
async fn a_reliable_subscription_replays_the_missed_sequence() {
    let running = App::new()
        .config(config())
        .plugin(ReliablePushPlugin::new())
        .socket("/ws-raw", kxed::net::Socket::new())
        .start()
        .await
        .expect("start");
    let addr = running.http_addr();

    let (mut raw_ws, _) = tokio_tungstenite::connect_async(format!("ws://{addr}/ws-raw"))
        .await
        .expect("raw socket");
    raw_ws
        .send(Message::Text(
            json!({ "type": "subscribe", "topic": "\0procedure:rp.1", "ref": "r0" })
                .to_string()
                .into(),
        ))
        .await
        .unwrap();
    let Some(Ok(Message::Text(rejected_internal))) = raw_ws.next().await else {
        panic!("expected reply");
    };
    let rejected_json: Value = serde_json::from_str(&rejected_internal).unwrap();
    assert_eq!(rejected_json["ok"], false, "{rejected_json}");

    raw_ws
        .send(Message::Text(
            json!({ "type": "subscribe", "topic": "rp.1", "ref": "r1" })
                .to_string()
                .into(),
        ))
        .await
        .unwrap();
    let Some(Ok(Message::Text(joined))) = raw_ws.next().await else {
        panic!("expected joined reply");
    };
    assert_eq!(serde_json::from_str::<Value>(&joined).unwrap()["ok"], true);

    let mut publisher = Client::connect(addr).await;
    publisher.call("rp_it.say", Value::Null).await;
    publisher.call("rp_it.say", Value::Null).await;
    for _ in 0..2 {
        loop {
            let frame = publisher.next().await;
            if frame["kind"] == "done" {
                break;
            }
        }
    }

    let mut subscriber = Client::connect(addr).await;
    let corr = subscriber.corr;
    subscriber.corr += 1;
    subscriber
        .send(json!({
            "corr": corr,
            "kind": "call",
            "name": "rp_it.room",
            "input": { "id": "1" },
            "resume_from": 0,
        }))
        .await;

    let first = subscriber.next().await;
    assert_eq!(first["corr"], corr);
    assert_eq!(first["kind"], "item", "first frame: {first}");
    assert_eq!(first["seq"], 1, "first: {first}");
    assert_eq!(first["payload"]["text"], "hi");
    let second = subscriber.next().await;
    assert_eq!(second["seq"], 2);

    raw_ws
        .send(Message::Text(
            json!({ "type": "unsubscribe", "topic": "rp.1", "ref": "r2" })
                .to_string()
                .into(),
        ))
        .await
        .unwrap();
    let Some(Ok(Message::Text(next_raw))) = raw_ws.next().await else {
        panic!("expected unsubscribe reply without leaked procedure events");
    };
    let unsub_reply: Value = serde_json::from_str(&next_raw).unwrap();
    assert_eq!(
        (unsub_reply["ref"].as_str(), unsub_reply["ok"].as_bool()),
        (Some("r2"), Some(true)),
        "raw Socket on `rp.1` must never receive private procedure events: {unsub_reply}"
    );

    running.shutdown().await.unwrap();
}

#[kxed::tokio::test(flavor = "multi_thread")]
async fn a_reliable_subscription_refuses_to_start_without_the_plugin() {
    let error = App::new()
        .config(config())
        .start()
        .await
        .err()
        .expect("a reliable subscription needs ReliablePushPlugin");
    let text = format!("{error}");
    assert!(
        text.contains("reliable"),
        "the error names the missing plugin: {text}"
    );
}
