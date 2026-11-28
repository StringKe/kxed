use super::*;
use futures_util::SinkExt;
use std::sync::Arc;
use tokio::sync::{mpsc, Notify};
use tokio_tungstenite::tungstenite::Message;

struct Released(mpsc::UnboundedSender<()>);

impl Drop for Released {
    fn drop(&mut self) {
        let _ = self.0.send(());
    }
}

/// 读泵停在未取走的帧上时读空闲不计时，回收靠 writer 的定时 Ping 写失败；Ping 间隔是 `min(15s, read_idle_timeout / 4)`，这里把读空闲配到 1s 让 Ping 每 250ms 发一次，并用读空闲计数为 0 证明连接不是被读空闲关掉的。
#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn an_untaken_data_frame_does_not_keep_a_departed_peer_alive() {
    let (released, mut observed) = mpsc::unbounded_channel();
    let config = crate::ephemeral::config()
        .with_override(
            "server.websocket.read_idle_timeout",
            kxed::serde_json::json!("1s"),
        )
        .expect("read idle override");
    let running = App::new()
        .config(config)
        .http_bind("127.0.0.1:0".parse().unwrap())
        .ws("/socket", move |socket: Ws| {
            let guard = Released(released.clone());
            async move {
                let _guard = guard;
                socket.send_text("ready")?;
                std::future::pending::<()>().await;
                Ok(())
            }
        })
        .start()
        .await
        .expect("start unread-frame app");
    for reset in [false, true] {
        let (mut socket, _) =
            tokio_tungstenite::connect_async(format!("ws://{}/socket", running.http))
                .await
                .expect("WebSocket connect");
        let ready = tokio::time::timeout(kxed_core::testing::EVENT_LIMIT, socket.next())
            .await
            .expect("handler ready")
            .expect("open stream")
            .expect("valid frame");
        assert_eq!(ready, Message::text("ready"));
        socket
            .send(Message::text("unread data"))
            .await
            .expect("send data frame");
        let tokio_tungstenite::MaybeTlsStream::Plain(stream) = socket.into_inner() else {
            panic!("plain WebSocket stream");
        };
        if reset {
            stream.set_zero_linger().expect("zero linger");
        }
        drop(stream);
        tokio::time::timeout(kxed_core::testing::EVENT_LIMIT, observed.recv())
            .await
            .unwrap_or_else(|_| {
                panic!("unread-frame handler still held after departure reset={reset}")
            })
            .expect("handler release notice");
    }
    let read_idle =
        "kxed_connection_read_timeout_total{protocol=\"websocket\",reason=\"read_idle\"}";
    assert_eq!(
        crate::transport_limits::metric(running.http, read_idle).await,
        0
    );
    running.shutdown().await.expect("shutdown");
}

async fn recv_after_release(mut socket: Ws, release: Arc<Notify>) -> Result<(), AppErr> {
    release.notified().await;
    let _ = socket.recv().await;
    std::future::pending::<()>().await;
    Ok(())
}

/// 已预读的一条数据帧没有被 `recv` 取走时读泵停读，排在它后面的 Ping 推迟到 handler 取走该帧之后才得到 Pong。
#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn ping_behind_an_untaken_data_frame_is_answered_after_recv() {
    let release = Arc::new(Notify::new());
    let running = App::new()
        .config(crate::ephemeral::config())
        .http_bind("127.0.0.1:0".parse().unwrap())
        .ws("/socket", {
            let release = release.clone();
            move |socket: Ws| recv_after_release(socket, release.clone())
        })
        .start()
        .await
        .expect("start read-ahead app");
    let (mut socket, _) = tokio_tungstenite::connect_async(format!("ws://{}/socket", running.http))
        .await
        .expect("WebSocket connect");
    socket
        .send(Message::text("data"))
        .await
        .expect("send data frame");
    let heartbeat = bytes::Bytes::from_static(b"heartbeat");
    socket
        .send(Message::Ping(heartbeat.clone()))
        .await
        .expect("send ping");
    let early = tokio::time::timeout(Duration::from_millis(500), socket.next()).await;
    assert!(early.is_err(), "the pong waits behind the untaken frame");

    release.notify_one();
    let answered = tokio::time::timeout(kxed_core::testing::EVENT_LIMIT, socket.next())
        .await
        .expect("pong after the handler takes the frame")
        .expect("open stream")
        .expect("valid frame");
    assert_eq!(answered, Message::Pong(heartbeat));
    running.shutdown().await.expect("shutdown");
}
