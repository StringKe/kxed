//! `Ws::filter_outbound`：topic 广播写进本连接前按回调改写或丢弃，回调 panic 按丢弃计数，同 topic 的其他连接照常收到原帧。

use futures_util::StreamExt;
use kxed::app::Running;
use kxed::net::{Ws, WsFrame};
use kxed::prelude::*;
use kxed_core::testing::EVENT_LIMIT;
use serde_json::{json, Value};
use tokio_tungstenite::tungstenite::Message;

type Socket =
    tokio_tungstenite::WebSocketStream<tokio_tungstenite::MaybeTlsStream<tokio::net::TcpStream>>;

#[event]
pub struct FilteredLine {
    pub text: String,
}

fn redact(topic: &str, frame: WsFrame) -> Option<WsFrame> {
    let WsFrame::Text(text) = &frame else {
        return Some(frame);
    };
    let text = text.as_str();
    if text.contains("boom") {
        panic!("the outbound filter panics on purpose");
    }
    if text.contains("hidden") {
        return None;
    }
    if text.contains("secret") {
        return Some(WsFrame::Text(format!("{topic}: redacted").into()));
    }
    Some(frame)
}

async fn member(mut socket: Ws, filtered: bool) -> Result<(), AppErr> {
    socket.join("room")?;
    if filtered {
        socket.filter_outbound(redact)?;
    }
    socket.send_text_wait("ready").await?;
    while socket.recv().await?.is_some() {}
    Ok(())
}

fn app() -> App {
    App::new()
        .config(crate::ephemeral::config())
        .routes(|router| {
            router.ws("/filtered", |socket| member(socket, true));
            router.ws("/plain", |socket| member(socket, false));
        })
}

async fn connect(running: &Running, path: &str) -> Socket {
    let (mut socket, _) =
        tokio_tungstenite::connect_async(format!("ws://{}{path}", running.http_addr()))
            .await
            .expect("WebSocket connect");
    assert_eq!(next_text(&mut socket).await, "ready");
    socket
}

async fn next_text(socket: &mut Socket) -> String {
    loop {
        let message = tokio::time::timeout(EVENT_LIMIT, socket.next())
            .await
            .expect("a frame in time")
            .expect("the socket stays open")
            .expect("WebSocket read");
        match message {
            Message::Text(text) => return text.as_str().to_owned(),
            Message::Ping(_) | Message::Pong(_) => {}
            other => panic!("expected a text frame, got {other:?}"),
        }
    }
}

fn envelope(text: &str) -> Value {
    json!({"kind": "FilteredLine", "body": {"text": text}, "topic": "room"})
}

async fn panics(running: &Running) -> u64 {
    let metrics = reqwest::Client::builder()
        .no_proxy()
        .build()
        .expect("client")
        .get(format!("http://{}/metrics", running.http_addr()))
        .send()
        .await
        .expect("metrics")
        .text()
        .await
        .expect("metrics body");
    metrics
        .lines()
        .find_map(|line| line.strip_prefix("kxed_topic_outbound_filter_panic_total "))
        .and_then(|value| value.trim().parse().ok())
        .expect("the panic counter is exported before any panic")
}

#[tokio::test(flavor = "multi_thread", worker_threads = 4)]
async fn filter_outbound_rewrites_drops_and_survives_a_panic() {
    let running = app().start().await.expect("start");
    let mut filtered = connect(&running, "/filtered").await;
    let mut plain = connect(&running, "/plain").await;
    let baseline = panics(&running).await;

    let sent = ["secret", "hidden", "boom", "public"];
    for text in sent {
        let line = FilteredLine {
            text: text.to_owned(),
        };
        running
            .app()
            .broadcast("room", line)
            .await
            .expect("broadcast");
    }

    assert_eq!(next_text(&mut filtered).await, "room: redacted");
    let public: Value = serde_json::from_str(&next_text(&mut filtered).await).expect("JSON");
    assert_eq!(
        public,
        envelope("public"),
        "the dropped and panicked frames never arrive"
    );
    for text in sent {
        let original: Value = serde_json::from_str(&next_text(&mut plain).await).expect("JSON");
        assert_eq!(
            original,
            envelope(text),
            "another member sees the original frames"
        );
    }
    assert_eq!(panics(&running).await, baseline + 1);
    running.shutdown().await.expect("shutdown");
}
