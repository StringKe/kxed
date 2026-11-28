//! 两个真实进程上的实时面测试共用的集群启动与 WebSocket 读写。

use futures_util::{SinkExt, StreamExt};
use kxed::testing::{TestCluster, EVENT_LIMIT};
use kxed::tokio;
use std::net::SocketAddr;
use std::time::Duration;
use tokio_tungstenite::tungstenite::Message;

pub type Socket =
    tokio_tungstenite::WebSocketStream<tokio_tungstenite::MaybeTlsStream<tokio::net::TcpStream>>;

/// 一次重试之间等对端进程的帧的时长：topic 成员关系要经 gossip 才被另一进程看到。
pub const SLICE: Duration = Duration::from_millis(300);

pub async fn cluster() -> (TestCluster, SocketAddr, SocketAddr) {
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

pub async fn connect(addr: SocketAddr, path: &str) -> Socket {
    let (socket, _) = tokio_tungstenite::connect_async(format!("ws://{addr}{path}"))
        .await
        .expect("WebSocket connect");
    socket
}

pub async fn send(socket: &mut Socket, text: String) {
    socket.send(Message::Text(text.into())).await.expect("send");
}

pub async fn next(socket: &mut Socket) -> Message {
    tokio::time::timeout(EVENT_LIMIT, frame(socket))
        .await
        .expect("a frame in time")
}

pub async fn frame(socket: &mut Socket) -> Message {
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

pub fn text(message: Message) -> String {
    match message {
        Message::Text(text) => text.as_str().to_owned(),
        other => panic!("expected a text frame, got {other:?}"),
    }
}
