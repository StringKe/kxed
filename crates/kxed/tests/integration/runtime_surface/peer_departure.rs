use super::*;
use futures_util::SinkExt;
use tokio::sync::mpsc;
use tokio_tungstenite::tungstenite::Message;

type Outcomes = mpsc::UnboundedSender<Result<(), String>>;

async fn drain_ws(mut socket: Ws, outcomes: Outcomes) -> Result<(), AppErr> {
    let outcome = loop {
        match socket.recv().await {
            Ok(Some(_)) => {}
            Ok(None) => break Ok(()),
            Err(error) => break Err(error.to_string()),
        }
    };
    let _ = outcomes.send(outcome);
    Ok(())
}

async fn drain_tcp(mut tcp: Tcp, outcomes: Outcomes) -> Result<(), AppErr> {
    let outcome = loop {
        match tcp.recv().await {
            Ok(Some(_)) => {}
            Ok(None) => break Ok(()),
            Err(error) => break Err(error.to_string()),
        }
    };
    let _ = outcomes.send(outcome);
    Ok(())
}

#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn abrupt_client_departure_ends_recv_without_error() {
    let (outcomes, mut observed) = mpsc::unbounded_channel();
    let running = App::new()
        .runtime_config(kxed::RuntimeConfig::ephemeral().expect("runtime config"))
        .http_bind("127.0.0.1:0".parse().unwrap())
        .ws("/socket", {
            let outcomes = outcomes.clone();
            move |socket: Ws| drain_ws(socket, outcomes.clone())
        })
        .tcp(
            "main",
            TcpService::new(move |tcp: Tcp| drain_tcp(tcp, outcomes.clone())),
        )
        .start()
        .await
        .expect("start peer departure app");
    for reset in [false, true] {
        let (mut socket, _) =
            tokio_tungstenite::connect_async(format!("ws://{}/socket", running.http))
                .await
                .expect("WebSocket connect");
        socket
            .send(Message::text("hello"))
            .await
            .expect("send frame");
        let tokio_tungstenite::MaybeTlsStream::Plain(stream) = socket.into_inner() else {
            panic!("plain WebSocket stream");
        };
        if reset {
            stream.set_zero_linger().expect("zero linger");
        }
        drop(stream);
        let outcome = tokio::time::timeout(kxed_core::testing::EVENT_LIMIT, observed.recv())
            .await
            .expect("WebSocket handler finished")
            .expect("outcome");
        assert_eq!(outcome, Ok(()), "WebSocket departure reset={reset}");
    }
    let mut stream =
        tokio::net::TcpStream::connect(running.tcp_addr("main").expect("TCP listener"))
            .await
            .expect("TCP connect");
    stream.write_all(b"\x05\x00\x00\x00hello").await.unwrap();
    tokio::time::sleep(Duration::from_millis(100)).await;
    stream.set_zero_linger().expect("zero linger");
    drop(stream);
    let outcome = tokio::time::timeout(kxed_core::testing::EVENT_LIMIT, observed.recv())
        .await
        .expect("TCP handler finished")
        .expect("outcome");
    assert_eq!(outcome, Ok(()), "TCP reset departure");
    running.shutdown().await.expect("shutdown");
}

async fn push_only(socket: Ws) -> Result<(), AppErr> {
    socket.send_text("ready").expect("push");
    std::future::pending::<()>().await;
    Ok(())
}

type Client =
    tokio_tungstenite::WebSocketStream<tokio_tungstenite::MaybeTlsStream<tokio::net::TcpStream>>;

async fn next_within_a_second(socket: &mut Client) -> Message {
    tokio::time::timeout(Duration::from_secs(1), socket.next())
        .await
        .expect("server answers within 1s")
        .expect("open stream")
        .expect("valid frame")
}

/// handler 从不调用 recv，客户端心跳 ping 与 close 仍由框架应答，客户端不会按 1011 超时断开。
#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn a_push_only_handler_still_answers_ping_and_close() {
    let running = App::new()
        .runtime_config(kxed::RuntimeConfig::ephemeral().expect("runtime config"))
        .http_bind("127.0.0.1:0".parse().unwrap())
        .ws("/socket", push_only)
        .start()
        .await
        .expect("start push-only app");
    let (mut socket, _) = tokio_tungstenite::connect_async(format!("ws://{}/socket", running.http))
        .await
        .expect("WebSocket connect");
    assert_eq!(
        next_within_a_second(&mut socket).await,
        Message::text("ready")
    );
    let heartbeat = bytes::Bytes::from_static(b"heartbeat");
    socket
        .send(Message::Ping(heartbeat.clone()))
        .await
        .expect("send ping");
    assert_eq!(
        next_within_a_second(&mut socket).await,
        Message::Pong(heartbeat)
    );
    socket.send(Message::Close(None)).await.expect("send close");
    assert!(matches!(
        next_within_a_second(&mut socket).await,
        Message::Close(_)
    ));
    running.shutdown().await.expect("shutdown");
}

struct Released(mpsc::UnboundedSender<&'static str>, &'static str);

impl Drop for Released {
    fn drop(&mut self) {
        let _ = self.0.send(self.1);
    }
}

/// handler 读完首帧后只等推送、不再 recv；对端离开后连接仍要在空闲探活内结束，handler 随之被丢弃。
#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn a_push_only_handler_is_released_after_its_peer_leaves() {
    let (released, mut observed) = mpsc::unbounded_channel();
    let running = App::new()
        .runtime_config(kxed::RuntimeConfig::ephemeral().expect("runtime config"))
        .http_bind("127.0.0.1:0".parse().unwrap())
        .ws("/socket", {
            let released = released.clone();
            move |mut socket: Ws| {
                let guard = Released(released.clone(), "websocket");
                async move {
                    let _guard = guard;
                    socket.recv().await?;
                    std::future::pending::<()>().await;
                    Ok(())
                }
            }
        })
        .tcp(
            "main",
            TcpService::new(move |mut tcp: Tcp| {
                let guard = Released(released.clone(), "tcp");
                async move {
                    let _guard = guard;
                    tcp.recv().await?;
                    std::future::pending::<()>().await;
                    Ok(())
                }
            }),
        )
        .start()
        .await
        .expect("start push-only app");
    let (mut socket, _) = tokio_tungstenite::connect_async(format!("ws://{}/socket", running.http))
        .await
        .expect("WebSocket connect");
    socket
        .send(Message::text("hello"))
        .await
        .expect("send frame");
    let tokio_tungstenite::MaybeTlsStream::Plain(ws_stream) = socket.into_inner() else {
        panic!("plain WebSocket stream");
    };
    let mut tcp = tokio::net::TcpStream::connect(running.tcp_addr("main").expect("TCP listener"))
        .await
        .expect("TCP connect");
    tcp.write_all(b"\x05\x00\x00\x00hello").await.unwrap();
    tokio::time::sleep(Duration::from_millis(100)).await;
    drop(ws_stream);
    tcp.set_zero_linger().expect("zero linger");
    drop(tcp);
    let mut seen = Vec::new();
    while seen.len() < 2 {
        let protocol = tokio::time::timeout(kxed_core::testing::EVENT_LIMIT, observed.recv())
            .await
            .unwrap_or_else(|_| {
                panic!("push-only handlers still held after 50s: released {seen:?}")
            })
            .expect("release notice");
        seen.push(protocol);
    }
    seen.sort_unstable();
    assert_eq!(seen, ["tcp", "websocket"]);
    running.shutdown().await.expect("shutdown");
}
