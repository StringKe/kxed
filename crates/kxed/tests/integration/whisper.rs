//! channels 的 whisper 帧：只转给同 topic 的其他连接，未订阅时被拒，每条连接每秒至多 10 帧，超出回 `denied` 而不断开。

use futures_util::{SinkExt, StreamExt};
use kxed::app::Running;
use kxed::net::channels;
use kxed::prelude::*;
use kxed_core::testing::EVENT_LIMIT;
use serde_json::{json, Value};
use tokio_tungstenite::tungstenite::Message;

type Socket =
    tokio_tungstenite::WebSocketStream<tokio_tungstenite::MaybeTlsStream<tokio::net::TcpStream>>;

#[event]
pub struct Notice {
    pub text: String,
}

fn app() -> App {
    App::new()
        .config(crate::ephemeral::config())
        .channel("room", |_, _| async { Ok(true) })
        .channel("news", |_, _| async { Ok(true) })
        .ws("/ws", channels())
}

async fn connect(running: &Running) -> Socket {
    let (socket, _) = tokio_tungstenite::connect_async(format!("ws://{}/ws", running.http_addr()))
        .await
        .expect("WebSocket connect");
    socket
}

async fn send(socket: &mut Socket, frame: Value) {
    socket
        .send(Message::Text(frame.to_string().into()))
        .await
        .expect("send");
}

async fn next_json(socket: &mut Socket) -> Value {
    loop {
        let message = tokio::time::timeout(EVENT_LIMIT, socket.next())
            .await
            .expect("a frame in time")
            .expect("the socket stays open")
            .expect("WebSocket read");
        match message {
            Message::Text(text) => return serde_json::from_str(text.as_str()).expect("JSON"),
            Message::Ping(_) | Message::Pong(_) => {}
            other => panic!("expected a text frame, got {other:?}"),
        }
    }
}

async fn subscribed(socket: &mut Socket, topic: &str) {
    send(socket, json!({"type": "subscribe", "topic": topic})).await;
    assert_eq!(
        next_json(socket).await,
        json!({"type": "subscribed", "topic": topic})
    );
}

fn whisper(n: u64) -> Value {
    json!({"type": "whisper", "topic": "room", "event": "typing", "data": {"n": n}})
}

fn whispered(n: u64) -> Value {
    json!({"kind": "kxed.whisper", "body": {"event": "typing", "data": {"n": n}}, "topic": "room"})
}

#[tokio::test(flavor = "multi_thread", worker_threads = 4)]
async fn whisper_reaches_the_other_subscribers_only() {
    let running = app().start().await.expect("start");
    let mut sender = connect(&running).await;
    let mut listener = connect(&running).await;
    let mut outsider = connect(&running).await;
    subscribed(&mut sender, "room").await;
    subscribed(&mut listener, "room").await;

    send(&mut sender, whisper(1)).await;
    assert_eq!(next_json(&mut listener).await, whispered(1));
    // 发送者若收到了自己的 whisper，它读到的下一帧就不会是 news 的订阅应答。
    subscribed(&mut sender, "news").await;

    send(&mut outsider, whisper(2)).await;
    assert_eq!(
        next_json(&mut outsider).await,
        json!({"type": "denied", "topic": "room", "status": 403, "error": "channel_not_subscribed", "event": "typing"})
    );
    running.shutdown().await.expect("shutdown");
}

#[tokio::test(flavor = "multi_thread", worker_threads = 4)]
async fn whisper_beyond_ten_a_second_is_denied_without_closing() {
    let running = app().start().await.expect("start");
    let mut sender = connect(&running).await;
    let mut listener = connect(&running).await;
    subscribed(&mut sender, "room").await;
    subscribed(&mut listener, "room").await;

    for n in 0..=10 {
        send(&mut sender, whisper(n)).await;
    }
    assert_eq!(
        next_json(&mut sender).await,
        json!({"type": "denied", "topic": "room", "status": 429, "error": "rate_limited", "event": "typing"})
    );
    subscribed(&mut sender, "news").await;

    for n in 0..10 {
        assert_eq!(next_json(&mut listener).await, whispered(n));
    }
    let marker = Notice {
        text: "after".to_owned(),
    };
    running
        .app()
        .broadcast("room", marker)
        .await
        .expect("broadcast");
    assert_eq!(
        next_json(&mut listener).await,
        json!({"kind": "Notice", "body": {"text": "after"}, "topic": "room"}),
        "the eleventh whisper was not forwarded"
    );
    running.shutdown().await.expect("shutdown");
}
