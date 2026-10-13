#![cfg(unix)]
//! 两个真实进程上的实时面：`broadcast(..).except(..)` 只跳过发送者自己，`disconnect_user` 关闭每个进程上绑定到该 uid 的连接。

use futures_util::{SinkExt, StreamExt};
use kxed::testing::{TestCluster, EVENT_LIMIT};
use kxed::tokio;
use std::net::SocketAddr;
use std::time::Duration;
use tokio::io::{AsyncReadExt, AsyncWriteExt};
use tokio_tungstenite::tungstenite::Message;

type Socket =
    tokio_tungstenite::WebSocketStream<tokio_tungstenite::MaybeTlsStream<tokio::net::TcpStream>>;

/// 一次重试之间等对端进程的帧的时长：topic 成员关系要经 gossip 才被另一进程看到。
const SLICE: Duration = Duration::from_millis(300);

async fn cluster() -> (TestCluster, SocketAddr, SocketAddr) {
    let cluster = TestCluster::builder(env!("CARGO_BIN_EXE_kxed-smoke"))
        .nodes(2)
        .start()
        .await
        .expect("start cluster");
    for node in 0..2 {
        cluster
            .wait_live_nodes(node, 2, EVENT_LIMIT)
            .await
            .expect("both members are live");
    }
    let first = cluster.node(0).expect("node 0 addresses").http;
    let second = cluster.node(1).expect("node 1 addresses").http;
    (cluster, first, second)
}

async fn post(addr: SocketAddr, path: &str) -> String {
    let mut stream = tokio::net::TcpStream::connect(addr).await.expect("connect");
    let request = format!(
        "POST {path} HTTP/1.1\r\nHost: {addr}\r\nContent-Length: 0\r\nConnection: close\r\n\r\n"
    );
    stream.write_all(request.as_bytes()).await.expect("write");
    let mut response = String::new();
    stream.read_to_string(&mut response).await.expect("read");
    response
}

/// 第一帧是要绑定的 uid，空串表示不绑定；服务端订阅聊天室后回 `joined`。
async fn join(addr: SocketAddr, uid: &str) -> Socket {
    let (mut socket, _) = tokio_tungstenite::connect_async(format!("ws://{addr}/realtime/chat"))
        .await
        .expect("WebSocket connect");
    say(&mut socket, uid).await;
    assert_eq!(text(next(&mut socket).await), "joined");
    socket
}

async fn say(socket: &mut Socket, text: &str) {
    socket
        .send(Message::Text(text.to_owned().into()))
        .await
        .expect("send");
}

async fn next(socket: &mut Socket) -> Message {
    tokio::time::timeout(EVENT_LIMIT, frame(socket))
        .await
        .expect("a frame in time")
}

async fn frame(socket: &mut Socket) -> Message {
    loop {
        let message = socket
            .next()
            .await
            .expect("the socket stays open")
            .expect("WebSocket read");
        if !matches!(message, Message::Ping(_) | Message::Pong(_)) {
            return message;
        }
    }
}

fn text(message: Message) -> String {
    match message {
        Message::Text(text) => text.as_str().to_owned(),
        other => panic!("expected a text frame, got {other:?}"),
    }
}

/// Event 信封里的 `body.text`。
fn said(message: Message) -> String {
    let envelope: kxed::serde_json::Value =
        kxed::serde_json::from_str(&text(message)).expect("JSON envelope");
    assert_eq!(envelope["kind"], "Said", "{envelope}");
    assert_eq!(envelope["topic"], "rooms.lobby", "{envelope}");
    envelope["body"]["text"].as_str().expect("text").to_owned()
}

/// 重复 `send` 直到 `watcher` 收到一帧：另一进程看到本进程的 topic 成员之前的广播到不了它。
async fn until_delivered<F>(watcher: &mut Socket, mut send: impl FnMut(usize) -> F) -> String
where
    F: std::future::Future<Output = ()>,
{
    tokio::time::timeout(EVENT_LIMIT, async {
        for round in 0.. {
            send(round).await;
            if let Ok(message) = tokio::time::timeout(SLICE, frame(watcher)).await {
                return said(message);
            }
        }
        unreachable!("the loop only ends by returning")
    })
    .await
    .expect("the broadcast reaches the other process")
}

#[kxed::tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn cluster_broadcast_except_skips_only_the_sender() {
    let (_cluster, first, second) = cluster().await;
    let sender = std::sync::Arc::new(tokio::sync::Mutex::new(join(first, "").await));
    let mut neighbour = join(first, "").await;
    let mut remote = join(second, "").await;

    let delivered = until_delivered(&mut remote, |round| {
        let sender = sender.clone();
        async move { say(&mut *sender.lock().await, &format!("hello-{round}")).await }
    })
    .await;
    assert!(delivered.starts_with("hello-"), "{delivered}");
    assert_eq!(said(next(&mut neighbour).await), "hello-0");

    // 发送者若收到过自己的任何一条 hello，它读到的第一帧就不会是另一进程发来的 marker。
    let response = post(second, "/realtime/say/marker").await;
    assert!(response.starts_with("HTTP/1.1 202"), "{response}");
    assert_eq!(said(next(&mut *sender.lock().await).await), "marker");
}

#[kxed::tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn cluster_disconnect_user_closes_connections_on_every_process() {
    let (_cluster, first, second) = cluster().await;
    let mut phone = join(first, "alice").await;
    let mut laptop = join(second, "alice").await;
    let mut bystander = join(second, "bob").await;
    let mut unbound = join(first, "").await;

    // 两个进程刚互见时 Fabric session 可能还没建好：通知没送到对端时返回 503 `busy`，本机已关闭，重试是幂等的。
    tokio::time::timeout(EVENT_LIMIT, async {
        loop {
            let response = post(first, "/realtime/disconnect/alice").await;
            if response.starts_with("HTTP/1.1 200") {
                return;
            }
            assert!(
                response.starts_with("HTTP/1.1 503") && response.contains("\"busy\""),
                "{response}"
            );
            tokio::time::sleep(SLICE).await;
        }
    })
    .await
    .expect("the notice reaches the other process");
    for socket in [&mut phone, &mut laptop] {
        match next(socket).await {
            Message::Close(Some(close)) => assert_eq!(u16::from(close.code), 4001),
            other => panic!("expected a 4001 close frame, got {other:?}"),
        }
    }

    // 另一用户与未绑定的连接都还开着：它们各自读到的第一帧是之后的广播，不是 close。
    let delivered = until_delivered(&mut bystander, |_| async move {
        let response = post(first, "/realtime/say/still-here").await;
        assert!(response.starts_with("HTTP/1.1 202"), "{response}");
    })
    .await;
    assert_eq!(delivered, "still-here");
    assert_eq!(said(next(&mut unbound).await), "still-here");
}
