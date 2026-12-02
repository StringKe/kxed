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
    [
        ("fabric.cluster.bind", "127.0.0.1:0"),
        ("fabric.gossip.bind", "127.0.0.1:0"),
        ("server.http.bind", "127.0.0.1:0"),
        ("server.tcp.bind", "127.0.0.1:0"),
        ("server.udp.bind", "127.0.0.1:0"),
        ("tasks.storage.url", "sqlite::memory:"),
    ]
    .into_iter()
    .fold(ConfigLoader::testing(), |l, (k, v)| {
        l.with_override(k, v).expect("ephemeral config override")
    })
}

#[derive(Debug, Clone, Serialize, Deserialize, utoipa::ToSchema)]
pub struct Said {
    pub text: String,
}

#[derive(Debug, Serialize, Deserialize, garde::Validate, utoipa::ToSchema)]
pub struct RoomInput {
    #[garde(length(chars, min = 1, max = 16))]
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

#[derive(Debug, Serialize, Deserialize, garde::Validate, utoipa::ToSchema)]
pub struct SayIn {
    #[garde(length(chars, min = 1, max = 16))]
    pub id: String,
    #[garde(length(chars, min = 1, max = 32))]
    pub text: String,
}

#[mutation(name = "rp_it.say_in", public)]
async fn say_in(ctx: &AppCtx, input: SayIn) -> Result<(), AppErr> {
    ctx.publish::<Said>(&input.id, Said { text: input.text })
        .await?;
    Ok(())
}

#[subscription(
    name = "rp_it.room", topic = "rp.{id}", emits = Said,
    delivery = "reliable", public, get = "/api/rp/rooms/{id}/events"
)]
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

type SseStream = (
    futures_util::stream::BoxStream<'static, Result<bytes::Bytes, reqwest::Error>>,
    String,
);

async fn next_sse((stream, buf): &mut SseStream) -> (Option<u64>, Option<u64>, String) {
    tokio::time::timeout(kxed_core::testing::EVENT_LIMIT, async {
        loop {
            if let Some(pos) = buf.find("\n\n") {
                let block: String = buf.drain(..pos + 2).collect();
                if block.lines().any(|l| l == "event: item") {
                    let id = block
                        .lines()
                        .find_map(|l| l.strip_prefix("id: ")?.parse().ok());
                    let data = block
                        .lines()
                        .find_map(|l| l.strip_prefix("data: "))
                        .unwrap();
                    let f: Value = serde_json::from_str(data).unwrap();
                    let text = f["payload"]["text"].as_str().unwrap().into();
                    return (id, f["seq"].as_u64(), text);
                }
                continue;
            }
            let chunk = stream.next().await.expect("sse open").expect("chunk");
            buf.push_str(std::str::from_utf8(&chunk).unwrap());
        }
    })
    .await
    .expect("sse item in time")
}

async fn open_sse(
    http: &reqwest::Client,
    addr: SocketAddr,
    room_id: &str,
    use_post: bool,
    last_id: Option<&str>,
) -> reqwest::Response {
    let mut req = if use_post {
        http.post(format!("http://{addr}/_rpc/rp_it.room"))
            .header("content-type", "application/json")
            .body(json!({ "id": room_id }).to_string())
    } else {
        http.get(format!("http://{addr}/api/rp/rooms/{room_id}/events"))
    };
    if let Some(id) = last_id {
        req = req.header("last-event-id", id);
    }
    req.send().await.expect("sse request")
}

async fn say_room(http: &reqwest::Client, addr: SocketAddr, room_id: &str, text: &str) {
    let resp = http
        .post(format!("http://{addr}/_rpc/rp_it.say_in"))
        .header("last-event-id", "not-a-seq")
        .json(&json!({ "id": room_id, "text": text }))
        .send()
        .await
        .expect("publish");
    assert_eq!(resp.status(), 200);
}

#[kxed::tokio::test(flavor = "multi_thread")]
async fn http_sse_get_and_post_resume_from_last_event_id_and_reject_bad_cursors() {
    let cfg = config()
        .with_override("reliable_push.retention", 2)
        .unwrap();
    let running = App::new()
        .config(cfg)
        .plugin(ReliablePushPlugin::new())
        .start()
        .await
        .expect("start");
    let addr = running.http_addr();
    let http = reqwest::Client::builder().no_proxy().build().unwrap();
    let open = |room_id: &'static str, use_post: bool, last_id: Option<&'static str>| {
        open_sse(&http, addr, room_id, use_post, last_id)
    };
    for (room_id, use_post) in [("sse-get", false), ("sse-post", true)] {
        let r1 = open(room_id, use_post, None).await;
        assert_eq!(r1.status(), 200);
        let mut s1 = (r1.bytes_stream().boxed(), String::new());
        say_room(&http, addr, room_id, "m1").await;
        assert_eq!(next_sse(&mut s1).await, (Some(1), Some(1), "m1".into()));
        drop(s1);
        for text in ["m2", "m3"] {
            say_room(&http, addr, room_id, text).await;
        }
        let r2 = open(room_id, use_post, Some("1")).await;
        assert_eq!(r2.status(), 200);
        let mut s2 = (r2.bytes_stream().boxed(), String::new());
        let (i2, i3) = (next_sse(&mut s2).await, next_sse(&mut s2).await);
        say_room(&http, addr, room_id, "m4").await;
        let i4 = next_sse(&mut s2).await;
        let expect = [(2, "m2"), (3, "m3"), (4, "m4")].map(|(n, t)| (Some(n), Some(n), t.into()));
        assert_eq!([i2, i3, i4], expect);
        drop(s2);
        let r3 = open(room_id, use_post, Some("4")).await;
        assert_eq!(r3.status(), 200);
        let mut s3 = (r3.bytes_stream().boxed(), String::new());
        say_room(&http, addr, room_id, "m5").await;
        assert_eq!(next_sse(&mut s3).await, (Some(5), Some(5), "m5".into()));
        drop(s3);
        for (cursor, status, code) in [
            ("not-a-seq", 400, "invalid_last_event_id"),
            ("1", 503, "topic_lagged"),
        ] {
            let resp = open(room_id, use_post, Some(cursor)).await;
            assert_eq!(resp.status().as_u16(), status);
            assert_eq!(resp.json::<Value>().await.unwrap()["error"], code);
        }
    }
    running.shutdown().await.unwrap();
}
