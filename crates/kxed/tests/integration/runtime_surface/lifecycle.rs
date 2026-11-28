use super::*;

#[tokio::test]
async fn explicit_shutdown_releases_the_app_slot_before_returning() {
    let first = App::new()
        .config(crate::ephemeral::config())
        .http_bind("127.0.0.1:0".parse().unwrap())
        .start()
        .await
        .expect("first app");
    first.shutdown().await.expect("first shutdown");

    let second = App::new()
        .config(crate::ephemeral::config())
        .http_bind("127.0.0.1:0".parse().unwrap())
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
        .config(crate::ephemeral::config())
        .http_bind("127.0.0.1:0".parse().unwrap())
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
    tokio::time::timeout(kxed_core::testing::EVENT_LIMIT, entered.notified())
        .await
        .expect("blocking request did not enter handler");

    let (status, metrics) = http_get(http, "/metrics").await;
    assert_eq!(status, 200);
    assert_eq!(
        metric_value(&metrics, "kxed_connection_registry_entries"),
        2
    );

    release.notify_one();
    let (status, body) = blocked.await.expect("blocking request task");
    assert_eq!(status, 200);
    assert!(body.contains("done"));

    let (status, metrics) = http_get(http, "/metrics").await;
    assert_eq!(status, 200);
    assert_eq!(
        metric_value(&metrics, "kxed_connection_registry_entries"),
        1
    );
    running.shutdown().await.expect("HTTP count shutdown");
}

#[tokio::test(flavor = "multi_thread", worker_threads = 4)]
async fn http_admission_holds_capacity_until_streaming_body_drop() {
    let entered = std::sync::Arc::new(tokio::sync::Notify::new());
    let release = std::sync::Arc::new(tokio::sync::Notify::new());
    let running = App::new()
        .config(test_config_with_http_limit(1))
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
    tokio::time::timeout(kxed_core::testing::EVENT_LIMIT, entered.notified())
        .await
        .expect("streaming request did not enter");

    let (status, body) = http_get(http, "/blocked-admission").await;
    assert_eq!(status, 503);
    assert!(body.contains("not accepting HTTP requests"));
    let (status, metrics) = http_get(http, "/metrics").await;
    assert_eq!(status, 200);
    assert_eq!(metric_value(&metrics, "kxed_http_request_in_flight"), 1);
    assert_eq!(metric_value(&metrics, "kxed_http_request_limit"), 1);
    assert_eq!(metric_value(&metrics, "kxed_http_operation_in_flight"), 1);
    assert_eq!(metric_value(&metrics, "kxed_http_operation_limit"), 64);
    assert!(metrics.contains("kxed_http_request_admission_reject_total{reason=\"busy\"} 1"));
    assert!(metrics.contains("kxed_http_request_admission_reject_total{reason=\"closed\"} 0"));
    assert!(metrics.contains("kxed_http_operation_admission_reject_total{reason=\"busy\"} 0"));

    let drain = running
        .app()
        .state::<kxed::http::HttpDrainSignal>()
        .expect("HTTP drain signal");
    let shutdown = tokio::spawn(running.shutdown());
    tokio::time::timeout(kxed_core::testing::EVENT_LIMIT, drain.draining())
        .await
        .expect("shutdown did not start the HTTP drain");
    assert!(!shutdown.is_finished());

    release.notify_one();
    assert_eq!(blocked.await.expect("streaming request task").0, 200);
    tokio::time::timeout(kxed_core::testing::EVENT_LIMIT, shutdown)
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
        .config(crate::ephemeral::config())
        .http_bind("127.0.0.1:0".parse().unwrap())
        .tcp(
            "main",
            TcpService::new({
                let retained_tx = retained_tx.clone();
                move |socket: Tcp| {
                    let retained_tx = retained_tx.clone();
                    async move {
                        let payload = Bytes::from(vec![0_u8; MAX_TCP_PAYLOAD]);
                        loop {
                            match socket.send_bytes(payload.clone()) {
                                Ok(()) => {}
                                Err(Reject::Busy) => break,
                                Err(reject) => return Err(AppErr::from(reject)),
                            }
                        }
                        if let Some(sender) = retained_tx.lock().unwrap().take() {
                            let _ = sender.send(socket);
                        }
                        Ok(())
                    }
                }
            }),
        )
        .start()
        .await
        .expect("start retained context app");
    let mut client =
        tokio::net::TcpStream::connect(running.tcp_addr("main").expect("TCP listener"))
            .await
            .expect("retained context client");
    let retained = tokio::time::timeout(kxed_core::testing::EVENT_LIMIT, retained_rx)
        .await
        .expect("outbound queue did not fill")
        .expect("handler did not retain context");
    assert_tcp_eventual_eof(&mut client).await;
    assert_eq!(
        retained.send_bytes(Bytes::from_static(b"after-close")),
        Err(Reject::Closed)
    );
    tokio::time::timeout(kxed_core::testing::EVENT_LIMIT, running.shutdown())
        .await
        .expect("retained context delayed shutdown")
        .expect("retained context shutdown");
}
