use super::*;

const FRAMES: u32 = 200;

async fn open_connections(http: std::net::SocketAddr) -> u64 {
    metric_value(
        &http_get(http, "/metrics").await.1,
        "kxed_connection_registry_entries",
    )
}

/// handler 返回后连接进入 FIFO drain：已入队的帧按序写完，之后才关闭 socket。
#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn frames_queued_before_the_handler_returns_are_drained_in_order() {
    let running = App::new()
        .config(crate::ephemeral::config())
        .http_bind("127.0.0.1:0".parse().unwrap())
        .tcp(
            "main",
            TcpService::new(|socket: Tcp| async move {
                for seq in 0..FRAMES {
                    socket.send_bytes(Bytes::copy_from_slice(&seq.to_le_bytes()))?;
                }
                Ok(())
            }),
        )
        .start()
        .await
        .expect("start drain app");
    let mut client =
        tokio::net::TcpStream::connect(running.tcp_addr("main").expect("TCP listener"))
            .await
            .expect("TCP connect");
    let mut received = Vec::new();
    tokio::time::timeout(
        kxed_core::testing::EVENT_LIMIT,
        client.read_to_end(&mut received),
    )
    .await
    .expect("drained socket did not close")
    .expect("read drained frames");
    let (frames, rest) = received.as_chunks::<8>();
    assert!(rest.is_empty());
    let sequence: Vec<u32> = frames
        .iter()
        .map(|frame| {
            assert_eq!(u32::from_le_bytes(frame[..4].try_into().unwrap()), 4);
            u32::from_le_bytes(frame[4..].try_into().unwrap())
        })
        .collect();
    assert_eq!(sequence, (0..FRAMES).collect::<Vec<_>>());
    running.shutdown().await.expect("shutdown");
}

/// 对端停止读取时 writer 卡在 socket 上；drain 在 1s 截止后放弃写并释放连接，而不是等 60s 的对端无响应超时。
#[tokio::test(flavor = "multi_thread", worker_threads = 4)]
async fn a_peer_that_stops_reading_is_released_at_the_drain_deadline() {
    let (returned_tx, returned_rx) = tokio::sync::oneshot::channel();
    let returned_tx = std::sync::Arc::new(std::sync::Mutex::new(Some(returned_tx)));
    let running = App::new()
        .config(crate::ephemeral::config())
        .http_bind("127.0.0.1:0".parse().unwrap())
        .tcp(
            "main",
            TcpService::new(move |socket: Tcp| {
                let returned_tx = returned_tx.clone();
                async move {
                    let payload = Bytes::from(vec![0_u8; 64 * 1024]);
                    let mut stalled = tokio::time::Instant::now();
                    while stalled.elapsed() < Duration::from_millis(300) {
                        match socket.send_bytes(payload.clone()) {
                            Ok(()) => stalled = tokio::time::Instant::now(),
                            Err(Reject::Busy) => {
                                tokio::time::sleep(Duration::from_millis(10)).await
                            }
                            Err(reject) => return Err(AppErr::from(reject)),
                        }
                    }
                    if let Some(sender) = returned_tx.lock().unwrap().take() {
                        let _ = sender.send(tokio::time::Instant::now());
                    }
                    Ok(())
                }
            }),
        )
        .start()
        .await
        .expect("start stalled peer app");
    let baseline = open_connections(running.http).await;
    let socket = tokio::net::TcpSocket::new_v4().expect("socket");
    socket
        .set_recv_buffer_size(4096)
        .expect("small receive buffer");
    let _client = socket
        .connect(running.tcp_addr("main").expect("TCP listener"))
        .await
        .expect("TCP connect");
    let returned = tokio::time::timeout(kxed_core::testing::EVENT_LIMIT, returned_rx)
        .await
        .expect("writer never stalled")
        .expect("handler dropped the signal");
    assert_eq!(
        open_connections(running.http).await,
        baseline + 1,
        "drain still owns the stalled connection"
    );

    tokio::time::timeout(kxed_core::testing::EVENT_LIMIT, async {
        while open_connections(running.http).await != baseline {
            tokio::time::sleep(Duration::from_millis(20)).await;
        }
    })
    .await
    .expect("stalled connection outlived the drain deadline");
    let released = returned.elapsed();
    assert!(
        released >= Duration::from_millis(900),
        "released after {released:?}, before the 1s drain deadline"
    );
    // 慢侧是 drain 期限过后连接仍被占住，由 EVENT_LIMIT 兜底。
    assert!(
        released
            < kxed_core::testing::geometric_midpoint(
                Duration::from_secs(1),
                kxed_core::testing::EVENT_LIMIT
            ),
        "released after {released:?}"
    );
    running.shutdown().await.expect("shutdown");
}
