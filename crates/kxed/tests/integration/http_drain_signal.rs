//! 长响应 handler 经 `HttpDrainSignal` 得知 HTTP 进入 drain，主动结束响应，而不是被 drain 切片强制取消。

use kxed::prelude::*;
use kxed::HttpDrainSignal;
use std::sync::Arc;
use std::time::Duration;
use tokio::io::{AsyncReadExt, AsyncWriteExt};
use tokio::sync::Notify;

const FAR_BEYOND_DRAIN: Duration = Duration::from_secs(60);

#[tokio::test(flavor = "multi_thread", worker_threads = 4)]
async fn a_long_poll_handler_finishes_its_response_when_drain_begins() {
    let entered = Arc::new(Notify::new());
    let handler_entered = entered.clone();
    let running = App::new()
        .runtime_config(RuntimeConfig::ephemeral().expect("runtime config"))
        .http_bind("127.0.0.1:0".parse().unwrap())
        .routes(move |router| {
            router.get("/poll", move |ctx: AppCtx| {
                let entered = handler_entered.clone();
                async move {
                    let signal = ctx.state::<HttpDrainSignal>().expect("drain signal state");
                    assert!(!signal.is_draining());
                    entered.notify_one();
                    // 远长于 drain 切片：只有 drain 信号能让它及时返回。
                    match tokio::time::timeout(FAR_BEYOND_DRAIN, signal.draining()).await {
                        Ok(()) => "drained",
                        Err(_) => "timed out",
                    }
                }
            });
        })
        .start()
        .await
        .expect("start");
    let addr = running.http_addr();
    let mut client = tokio::net::TcpStream::connect(addr).await.expect("connect");
    let request = format!("GET /poll HTTP/1.1\r\nHost: {addr}\r\nConnection: close\r\n\r\n");
    client.write_all(request.as_bytes()).await.expect("request");
    entered.notified().await;

    let shutdown = tokio::spawn(running.shutdown());
    let mut response = String::new();
    tokio::time::timeout(
        kxed_core::testing::EVENT_LIMIT,
        client.read_to_string(&mut response),
    )
    .await
    .expect("the response must finish once drain begins")
    .expect("response");
    assert!(response.starts_with("HTTP/1.1 200"), "{response:?}");
    assert!(response.ends_with("drained"), "{response:?}");
    shutdown.await.expect("shutdown task").expect("shutdown");
}
