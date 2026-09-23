use super::*;

#[tokio::test]
async fn explicit_shutdown_releases_the_app_slot_before_returning() {
    let first = App::new()
        .runtime_config(kxed::RuntimeConfig::ephemeral().unwrap())
        .http_bind("127.0.0.1:0".parse().unwrap())
        .tcp_bind("127.0.0.1:0".parse().unwrap())
        .udp_bind("127.0.0.1:0".parse().unwrap())
        .start()
        .await
        .expect("first app");
    first.shutdown().await.expect("first shutdown");

    let second = App::new()
        .runtime_config(kxed::RuntimeConfig::ephemeral().unwrap())
        .http_bind("127.0.0.1:0".parse().unwrap())
        .tcp_bind("127.0.0.1:0".parse().unwrap())
        .udp_bind("127.0.0.1:0".parse().unwrap())
        .start()
        .await
        .expect("app slot was not released synchronously");
    second.shutdown().await.expect("second shutdown");
}
#[tokio::test]
async fn http_request_connection_count_is_scoped_to_the_response() {
    let entered = std::sync::Arc::new(tokio::sync::Notify::new());
    let release = std::sync::Arc::new(tokio::sync::Notify::new());
    let running = App::new()
        .runtime_config(kxed::RuntimeConfig::ephemeral().unwrap())
        .http_bind("127.0.0.1:0".parse().unwrap())
        .tcp_bind("127.0.0.1:0".parse().unwrap())
        .udp_bind("127.0.0.1:0".parse().unwrap())
        .routes({
            let entered = entered.clone();
            let release = release.clone();
            move |router| {
                router.get("/blocked", move || {
                    let entered = entered.clone();
                    let release = release.clone();
                    async move {
                        let body = futures_util::stream::once(async move {
                            entered.notify_one();
                            release.notified().await;
                            Ok::<_, std::convert::Infallible>(Bytes::from_static(b"done"))
                        });
                        kxed::axum::body::Body::from_stream(body)
                    }
                });
            }
        })
        .start()
        .await
        .expect("start HTTP connection count app");

    let http = running.http_addr();
    let blocked = tokio::spawn(http_get(http, "/blocked"));
    tokio::time::timeout(Duration::from_secs(2), entered.notified())
        .await
        .expect("blocking request did not enter handler");

    let (status, metrics) = http_get(http, "/metrics").await;
    assert_eq!(status, 200);
    assert_eq!(metric_value(&metrics, "kxed_connections"), 2);

    release.notify_waiters();
    let (status, body) = blocked.await.expect("blocking request task");
    assert_eq!(status, 200);
    assert!(body.contains("done"));

    let (status, metrics) = http_get(http, "/metrics").await;
    assert_eq!(status, 200);
    assert_eq!(metric_value(&metrics, "kxed_connections"), 1);
    running.shutdown().await.expect("HTTP count shutdown");
}

#[tokio::test(flavor = "multi_thread", worker_threads = 4)]
async fn http_admission_holds_capacity_until_streaming_body_drop() {
    let entered = std::sync::Arc::new(tokio::sync::Notify::new());
    let release = std::sync::Arc::new(tokio::sync::Notify::new());
    let running = App::new()
        .runtime_config(test_runtime_config_with_http_limit(1))
        .routes({
            let entered = entered.clone();
            let release = release.clone();
            move |router| {
                router.get("/blocked-admission", move || {
                    let entered = entered.clone();
                    let release = release.clone();
                    async move {
                        let body = futures_util::stream::once(async move {
                            entered.notify_one();
                            release.notified().await;
                            Ok::<_, std::convert::Infallible>(Bytes::from_static(b"done"))
                        });
                        kxed::axum::body::Body::from_stream(body)
                    }
                });
            }
        })
        .start()
        .await
        .expect("start bounded HTTP app");

    let http = running.http_addr();
    let blocked = tokio::spawn(http_get(http, "/blocked-admission"));
    tokio::time::timeout(Duration::from_secs(2), entered.notified())
        .await
        .expect("streaming request did not enter");

    let (status, body) = http_get(http, "/blocked-admission").await;
    assert_eq!(status, 503);
    assert!(body.contains("not accepting HTTP requests"));
    let (status, metrics) = http_get(http, "/metrics").await;
    assert_eq!(status, 200);
    assert_eq!(metric_value(&metrics, "kxed_http_requests_in_flight"), 1);
    assert_eq!(metric_value(&metrics, "kxed_http_request_limit"), 1);
    assert_eq!(metric_value(&metrics, "kxed_http_operations_in_flight"), 1);
    assert_eq!(metric_value(&metrics, "kxed_http_operations_limit"), 64);
    assert!(metrics.contains("kxed_http_request_admission_reject_total{reason=\"busy\"} 1"));
    assert!(metrics.contains("kxed_http_request_admission_reject_total{reason=\"closed\"} 0"));
    assert!(metrics.contains("kxed_http_operations_admission_reject_total{reason=\"busy\"} 0"));

    let shutdown = tokio::spawn(running.shutdown());
    tokio::time::sleep(Duration::from_millis(20)).await;
    assert!(!shutdown.is_finished());

    release.notify_waiters();
    assert_eq!(blocked.await.expect("streaming request task").0, 200);
    tokio::time::timeout(Duration::from_secs(2), shutdown)
        .await
        .expect("shutdown did not finish after response body drop")
        .expect("shutdown task")
        .expect("bounded HTTP shutdown");
}

#[tokio::test(flavor = "multi_thread", worker_threads = 4)]
async fn full_outbound_queue_and_retained_context_do_not_keep_writer_alive() {
    let (retained_tx, retained_rx) = tokio::sync::oneshot::channel();
    let retained_tx = std::sync::Arc::new(std::sync::Mutex::new(Some(retained_tx)));
    let running = App::new()
        .runtime_config(kxed::RuntimeConfig::ephemeral().unwrap())
        .http_bind("127.0.0.1:0".parse().unwrap())
        .tcp_bind("127.0.0.1:0".parse().unwrap())
        .udp_bind("127.0.0.1:0".parse().unwrap())
        .on_tcp({
            let retained_tx = retained_tx.clone();
            move |_socket: Tcp, ctx: ConnCtx| {
                let retained_tx = retained_tx.clone();
                async move {
                    let payload = Bytes::from(vec![0_u8; MAX_TCP_PAYLOAD]);
                    loop {
                        match ctx.send_bytes(payload.clone()) {
                            Ok(()) => {}
                            Err(Reject::Busy) => break,
                            Err(reject) => return Err(AppErr::from(reject)),
                        }
                    }
                    if let Some(sender) = retained_tx.lock().unwrap().take() {
                        let _ = sender.send(ctx.clone());
                    }
                    Ok(())
                }
            }
        })
        .start()
        .await
        .expect("start retained context app");
    let mut client = tokio::net::TcpStream::connect(running.tcp.expect("TCP listener"))
        .await
        .expect("retained context client");
    let retained = tokio::time::timeout(Duration::from_secs(2), retained_rx)
        .await
        .expect("outbound queue did not fill")
        .expect("handler did not retain context");
    assert_tcp_eventual_eof(&mut client).await;
    assert_eq!(
        retained.send_bytes(Bytes::from_static(b"after-close")),
        Err(Reject::Closed)
    );
    tokio::time::timeout(Duration::from_secs(2), running.shutdown())
        .await
        .expect("retained context delayed shutdown")
        .expect("retained context shutdown");
}
