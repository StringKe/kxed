//! channels 的 whisper 帧：只在 `App::allow_whisper` 放行的 topic 上转给同 topic 的其他连接，未订阅、`data` 过大
//! 与超出速率时回 `denied` 而不断开。

use futures_util::{SinkExt, StreamExt};
use kxed::app::Running;
use kxed::net::channels;
use kxed::prelude::*;
use kxed_core::testing::EVENT_LIMIT;
use serde_json::{json, Value};
use tokio_tungstenite::tungstenite::Message;

/// 每条连接每秒至多转发的 whisper 数；窗口开头的这些帧一定转发。
const PER_WINDOW: u64 = 10;
/// 连发的帧数取速率的 10 倍：全部处理完要超过 10 个窗口才会一帧都不拒。
const BURST: u64 = PER_WINDOW * 10;

type Socket =
    tokio_tungstenite::WebSocketStream<tokio_tungstenite::MaybeTlsStream<tokio::net::TcpStream>>;

#[event]
pub struct WhisperMarker {
    pub text: String,
}

fn app() -> App {
    App::new()
        .config(crate::ephemeral::config())
        .channel("room", |_, _| async { Ok(true) })
        .channel("news", |_, _| async { Ok(true) })
        .allow_whisper("room")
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
async fn whisper_is_off_unless_allowed_and_large_data_is_denied() {
    let running = app().start().await.expect("start");
    let mut sender = connect(&running).await;
    let mut listener = connect(&running).await;
    for topic in ["room", "news"] {
        subscribed(&mut sender, topic).await;
        subscribed(&mut listener, topic).await;
    }

    send(
        &mut sender,
        json!({"type": "whisper", "topic": "news", "event": "typing"}),
    )
    .await;
    assert_eq!(
        next_json(&mut sender).await,
        json!({"type": "denied", "topic": "news", "status": 403, "error": "topic_whisper_denied", "event": "typing"})
    );
    let large = json!({"type": "whisper", "topic": "room", "event": "typing", "data": "x".repeat(5 * 1024)});
    send(&mut sender, large).await;
    assert_eq!(
        next_json(&mut sender).await,
        json!({"type": "denied", "topic": "room", "status": 413, "error": "topic_whisper_too_large", "event": "typing"})
    );
    // 前两帧若被转发，监听方先读到的就不是这一帧。
    send(&mut sender, whisper(3)).await;
    assert_eq!(next_json(&mut listener).await, whispered(3));
    running.shutdown().await.expect("shutdown");
}

#[tokio::test(flavor = "multi_thread", worker_threads = 4)]
async fn whisper_beyond_the_rate_is_denied_without_closing() {
    let running = app().start().await.expect("start");
    let mut sender = connect(&running).await;
    let mut listener = connect(&running).await;
    subscribed(&mut sender, "room").await;
    subscribed(&mut listener, "room").await;

    // 窗口的计时语义由 whisper.rs 的单元测试用给定时刻证明；这里只证明接线：
    // 每一帧要么转发、要么回 429，二者合计等于发出数，连接始终可用。
    for n in 0..BURST {
        send(&mut sender, whisper(n)).await;
    }
    send(&mut sender, json!({"type": "subscribe", "topic": "news"})).await;
    let rate_limited = json!({"type": "denied", "topic": "room", "status": 429, "error": "rate_limited", "event": "typing"});
    let mut denied = 0;
    loop {
        let reply = next_json(&mut sender).await;
        if reply == json!({"type": "subscribed", "topic": "news"}) {
            break;
        }
        assert_eq!(reply, rate_limited);
        denied += 1;
    }

    let marker = WhisperMarker {
        text: "after".to_owned(),
    };
    running
        .app()
        .broadcast("room", marker)
        .await
        .expect("broadcast");
    let mut forwarded = Vec::new();
    loop {
        let frame = next_json(&mut listener).await;
        if frame["kind"] == "WhisperMarker" {
            break;
        }
        forwarded.push(frame["body"]["data"]["n"].as_u64().expect("whisper data"));
    }
    assert_eq!(forwarded.len() as u64 + denied, BURST);
    assert_eq!(
        forwarded[..PER_WINDOW as usize],
        (0..PER_WINDOW).collect::<Vec<_>>()
    );
    assert!(forwarded.windows(2).all(|pair| pair[0] < pair[1]));
    assert!(denied > 0, "a burst of {BURST} whispers exceeds the rate");
    running.shutdown().await.expect("shutdown");
}
