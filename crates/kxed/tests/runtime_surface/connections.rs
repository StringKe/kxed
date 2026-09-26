use super::*;

#[tokio::test(flavor = "multi_thread", worker_threads = 4)]
async fn shutdown_cancels_hung_connection_and_blocked_writer() {
    let (started_tx, started_rx) = tokio::sync::oneshot::channel();
    let started_tx = std::sync::Arc::new(std::sync::Mutex::new(Some(started_tx)));
    let runtime = kxed::RuntimeConfig::ephemeral().expect("runtime config");
    let running = App::new()
        .runtime_config(runtime)
        .http_bind("127.0.0.1:0".parse().unwrap())
        .tcp_bind("127.0.0.1:0".parse().unwrap())
        .udp_bind("127.0.0.1:0".parse().unwrap())
        .on_tcp({
            let started_tx = started_tx.clone();
            move |socket: Tcp, _ctx: ConnCtx| {
                let started_tx = started_tx.clone();
                async move {
                    let payload = Bytes::from(vec![0_u8; 64 * 1024]);
                    loop {
                        match socket.send_bytes(payload.clone()) {
                            Ok(()) => {}
                            Err(Reject::Busy) => break,
                            Err(reject) => return Err(AppErr::from(reject)),
                        }
                    }
                    if let Some(sender) = started_tx.lock().unwrap().take() {
                        let _ = sender.send(());
                    }
                    let result = std::future::pending::<Result<(), AppErr>>().await;
                    drop(socket);
                    result
                }
            }
        })
        .start()
        .await
        .expect("start hung connection app");
    let mut client = tokio::net::TcpStream::connect(running.tcp.expect("TCP listener"))
        .await
        .expect("TCP connect");
    tokio::time::timeout(Duration::from_secs(2), started_rx)
        .await
        .expect("writer did not saturate")
        .expect("handler stopped before saturation");

    tokio::time::timeout(Duration::from_secs(2), running.shutdown())
        .await
        .expect("hung connection exceeded the shutdown bound")
        .expect("hung connection shutdown");
    tokio::time::timeout(Duration::from_secs(2), async {
        let mut buffer = [0_u8; 64 * 1024];
        loop {
            match client.read(&mut buffer).await {
                Ok(0) | Err(_) => break,
                Ok(_) => {}
            }
        }
    })
    .await
    .expect("detached TCP writer kept the socket open after shutdown");
}
#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn websocket_request_cancellation_lasts_until_the_connection_ends() {
    let observed = std::sync::Arc::new(std::sync::Mutex::new(None::<RequestContext>));
    let running = App::new()
        .runtime_config(kxed::RuntimeConfig::ephemeral().expect("runtime config"))
        .http_bind("127.0.0.1:0".parse().unwrap())
        .ws("/socket", {
            let observed = observed.clone();
            move |socket: Ws, ctx: ConnCtx| {
                let observed = observed.clone();
                async move {
                    let request = ctx.request_context().expect("request context").clone();
                    // 给 101 响应体留出结束时间，upgrade 请求的 guard 此时已经释放。
                    tokio::time::sleep(Duration::from_millis(100)).await;
                    let cancelled = request.cancellation().expect("token").is_cancelled();
                    *observed.lock().unwrap() = Some(request);
                    socket
                        .send_text_wait(format!("cancelled:{cancelled}"))
                        .await?;
                    Ok(())
                }
            }
        })
        .start()
        .await
        .expect("start WebSocket app");
    let (mut socket, _) = tokio_tungstenite::connect_async(format!("ws://{}/socket", running.http))
        .await
        .expect("WebSocket connect");
    let message = socket.next().await.expect("message").expect("frame");
    assert_eq!(message.to_text().unwrap(), "cancelled:false");
    let request = observed.lock().unwrap().take().expect("observed context");
    tokio::time::timeout(
        Duration::from_secs(2),
        request.cancellation().unwrap().cancelled(),
    )
    .await
    .expect("connection end did not cancel its request context");
    running.shutdown().await.expect("shutdown");
}

#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn connection_handler_panic_is_isolated_and_cleans_presence() {
    let runtime = kxed::RuntimeConfig::ephemeral().expect("runtime config");
    let running = App::new()
        .runtime_config(runtime)
        .http_bind("127.0.0.1:0".parse().unwrap())
        .tcp_bind("127.0.0.1:0".parse().unwrap())
        .udp_bind("127.0.0.1:0".parse().unwrap())
        .on_tcp(panicking_tcp)
        .start()
        .await
        .expect("start panic probe app");
    let app = running.app_ctx();
    let _client = tokio::net::TcpStream::connect(running.tcp.expect("TCP listener"))
        .await
        .expect("TCP panic probe");
    tokio::time::timeout(Duration::from_secs(30), async {
        loop {
            let (_, metrics) = http_get(running.http, "/metrics").await;
            if metric_value(&metrics, "kxed_handler_panic_total") == 1 {
                break;
            }
            tokio::time::sleep(Duration::from_millis(5)).await;
        }
    })
    .await
    .expect("handler panic was not counted");
    assert_eq!(http_get(running.http, "/healthz").await.0, 200);
    assert_eq!(http_get(running.http, "/readyz").await.0, 200);
    assert_eq!(
        app.push(Uid(Bytes::from_static(PANIC_UID)), Notice { value: 9 }),
        Err(Reject::NoRoute)
    );
    running.shutdown().await.expect("panic-isolated shutdown");
}

#[tokio::test(flavor = "multi_thread", worker_threads = 4)]
async fn custom_tcp_framer_handles_streaming_errors_and_shutdown() {
    let runtime = kxed::RuntimeConfig::ephemeral().expect("runtime config");
    let running = App::new()
        .runtime_config(runtime)
        .http_bind("127.0.0.1:0".parse().unwrap())
        .tcp_bind("127.0.0.1:0".parse().unwrap())
        .udp_bind("127.0.0.1:0".parse().unwrap())
        .tcp_framer(BigEndianTcpFramer)
        .on_tcp(custom_framed_tcp)
        .start()
        .await
        .expect("start custom framed app");
    let target = running.tcp.expect("TCP listener");

    let mut streaming = tokio::net::TcpStream::connect(target)
        .await
        .expect("streaming client");
    let notice = read_big_endian_frame(&mut streaming).await;
    assert_eq!(postcard::from_bytes::<Notice>(&notice).unwrap().value, 77);
    let first = big_endian_frame(b"partial");
    let second = big_endian_frame(b"second");
    streaming.write_all(&first[..1]).await.unwrap();
    tokio::task::yield_now().await;
    let mut remainder = first[1..].to_vec();
    remainder.extend_from_slice(&second);
    streaming.write_all(&remainder).await.unwrap();
    assert_eq!(read_big_endian_frame(&mut streaming).await, b"partial");
    assert_eq!(read_big_endian_frame(&mut streaming).await, b"second");
    drop(streaming);

    let mut encoder_error = tokio::net::TcpStream::connect(target)
        .await
        .expect("encoder error client");
    let _ = read_big_endian_frame(&mut encoder_error).await;
    encoder_error
        .write_all(&big_endian_frame(b"writer-error"))
        .await
        .unwrap();
    assert_tcp_eof(&mut encoder_error).await;

    let mut decoder_error = tokio::net::TcpStream::connect(target)
        .await
        .expect("decoder error client");
    let _ = read_big_endian_frame(&mut decoder_error).await;
    decoder_error
        .write_all(&((MAX_TCP_PAYLOAD as u32) + 1).to_be_bytes())
        .await
        .unwrap();
    assert_tcp_eof(&mut decoder_error).await;

    let mut shutdown_client = tokio::net::TcpStream::connect(target)
        .await
        .expect("shutdown client");
    let _ = read_big_endian_frame(&mut shutdown_client).await;
    let shutdown = tokio::spawn(async move { running.shutdown().await });
    assert_tcp_eof(&mut shutdown_client).await;
    shutdown
        .await
        .expect("shutdown task")
        .expect("custom framed shutdown");
}
