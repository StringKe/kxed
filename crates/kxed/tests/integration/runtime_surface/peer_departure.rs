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
        .tcp_bind("127.0.0.1:0".parse().unwrap())
        .ws("/socket", {
            let outcomes = outcomes.clone();
            move |socket: Ws, _ctx: ConnCtx| drain_ws(socket, outcomes.clone())
        })
        .on_tcp(move |tcp: Tcp, _ctx: ConnCtx| drain_tcp(tcp, outcomes.clone()))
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
        let outcome = tokio::time::timeout(Duration::from_secs(5), observed.recv())
            .await
            .expect("WebSocket handler finished")
            .expect("outcome");
        assert_eq!(outcome, Ok(()), "WebSocket departure reset={reset}");
    }
    let mut stream = tokio::net::TcpStream::connect(running.tcp.expect("TCP listener"))
        .await
        .expect("TCP connect");
    stream.write_all(b"\x05\x00\x00\x00hello").await.unwrap();
    tokio::time::sleep(Duration::from_millis(100)).await;
    stream.set_zero_linger().expect("zero linger");
    drop(stream);
    let outcome = tokio::time::timeout(Duration::from_secs(5), observed.recv())
        .await
        .expect("TCP handler finished")
        .expect("outcome");
    assert_eq!(outcome, Ok(()), "TCP reset departure");
    running.shutdown().await.expect("shutdown");
}
