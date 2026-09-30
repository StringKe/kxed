use super::*;
use futures_util::SinkExt;
use std::sync::Arc;
use tokio::sync::Notify;
use tokio_tungstenite::tungstenite::Message;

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
        .runtime_config(kxed::RuntimeConfig::ephemeral().expect("runtime config"))
        .http_bind("127.0.0.1:0".parse().unwrap())
        .ws("/socket", {
            let release = release.clone();
            move |socket: Ws, _ctx: ConnCtx| recv_after_release(socket, release.clone())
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
    let answered = tokio::time::timeout(Duration::from_secs(5), socket.next())
        .await
        .expect("pong after the handler takes the frame")
        .expect("open stream")
        .expect("valid frame");
    assert_eq!(answered, Message::Pong(heartbeat));
    running.shutdown().await.expect("shutdown");
}
