//! 入站 WebSocket 消息超过 65536 字节（单帧或分片重组后）时连接以 1009 关闭，handler 不接收该超限消息，同进程其余连接正常收发。

use futures_util::{SinkExt, StreamExt};
use kxed::app::Running;
use kxed::net::{Ws, WsFrame};
use kxed::prelude::*;
use kxed_core::testing::EVENT_LIMIT;
use std::sync::{Arc, Mutex};
use tokio_tungstenite::tungstenite::protocol::frame::coding::{CloseCode, Data, OpCode};
use tokio_tungstenite::tungstenite::protocol::frame::Frame;
use tokio_tungstenite::tungstenite::Message;

type Socket =
    tokio_tungstenite::WebSocketStream<tokio_tungstenite::MaybeTlsStream<tokio::net::TcpStream>>;

const LIMIT: usize = 64 * 1024;

/// handler 收到的每条消息的字节数，按到达顺序记录。
type Received = Arc<Mutex<Vec<usize>>>;

async fn start(received: Received) -> Running {
    App::new()
        .config(crate::ephemeral::config())
        .ws("/echo", move |mut socket: Ws| {
            let received = received.clone();
            async move {
                while let Some(frame) = socket.recv().await? {
                    let length = match &frame {
                        WsFrame::Text(text) => text.len(),
                        WsFrame::Binary(bytes) => bytes.len(),
                    };
                    received.lock().unwrap().push(length);
                    socket.send_text(length.to_string())?;
                }
                Ok(())
            }
        })
        .start()
        .await
        .expect("start")
}

async fn connect(running: &Running) -> Socket {
    let (socket, _) =
        tokio_tungstenite::connect_async(format!("ws://{}/echo", running.http_addr()))
            .await
            .expect("WebSocket upgrade");
    socket
}

async fn next(socket: &mut Socket) -> Option<Message> {
    loop {
        let message = tokio::time::timeout(EVENT_LIMIT, socket.next())
            .await
            .expect("a frame in time")?
            .expect("the server closes with a close frame, not a reset");
        if !matches!(message, Message::Ping(_) | Message::Pong(_)) {
            return Some(message);
        }
    }
}

async fn echo(socket: &mut Socket, length: usize) {
    socket
        .send(Message::Text("x".repeat(length).into()))
        .await
        .expect("send");
    match next(socket).await {
        Some(Message::Text(text)) => assert_eq!(text.as_str(), length.to_string()),
        other => panic!("expected the echoed length, got {other:?}"),
    }
}

async fn assert_closed_with_1009(socket: &mut Socket) {
    match next(socket).await {
        Some(Message::Close(Some(frame))) => assert_eq!(frame.code, CloseCode::Size, "{frame:?}"),
        other => panic!("expected a 1009 close frame, got {other:?}"),
    }
}

#[tokio::test(flavor = "multi_thread", worker_threads = 4)]
async fn an_oversized_message_closes_only_its_connection_with_1009() {
    let received = Received::default();
    let running = start(received.clone()).await;
    let mut oversized = connect(&running).await;
    let mut bystander = connect(&running).await;
    echo(&mut oversized, LIMIT).await;
    echo(&mut bystander, 4).await;

    oversized
        .send(Message::Text("y".repeat(LIMIT + 1).into()))
        .await
        .expect("send the oversized message");
    assert_closed_with_1009(&mut oversized).await;

    echo(&mut bystander, 5).await;
    echo(&mut connect(&running).await, 6).await;
    assert_eq!(*received.lock().unwrap(), [LIMIT, 4, 5, 6]);
    running.shutdown().await.expect("shutdown");
}

/// 每个分片都在上限内，重组后的总长度超限：同样以 1009 关闭，handler 一个分片也收不到。
#[tokio::test(flavor = "multi_thread", worker_threads = 4)]
async fn a_fragmented_message_over_the_limit_closes_with_1009() {
    let received = Received::default();
    let running = start(received.clone()).await;
    let mut fragmented = connect(&running).await;
    let mut bystander = connect(&running).await;
    let half = vec![b'z'; LIMIT / 2 + 1];

    fragmented
        .send(Message::Frame(Frame::message(
            half.clone(),
            OpCode::Data(Data::Text),
            false,
        )))
        .await
        .expect("send the first fragment");
    fragmented
        .send(Message::Frame(Frame::message(
            half,
            OpCode::Data(Data::Continue),
            true,
        )))
        .await
        .expect("send the last fragment");
    assert_closed_with_1009(&mut fragmented).await;

    echo(&mut bystander, 7).await;
    assert_eq!(*received.lock().unwrap(), [7]);
    running.shutdown().await.expect("shutdown");
}
