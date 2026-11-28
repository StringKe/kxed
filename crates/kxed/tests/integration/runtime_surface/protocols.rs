use super::*;

#[tokio::test(flavor = "multi_thread", worker_threads = 4)]
async fn all_protocol_surfaces_and_shutdown() {
    let running = App::new()
        .config(crate::ephemeral::config())
        .http_bind("127.0.0.1:0".parse().unwrap())
        .udp_idle_timeout(Duration::from_millis(80))
        .metrics_text("kxed_test_metric 7\n")
        .routes(|router| {
            router.get("/context", with_context);
            router.ws("/socket", websocket);
        })
        .tcp("main", TcpService::new(tcp))
        .udp("main", UdpService::new(udp))
        .start()
        .await
        .expect("start");

    let app = running.app().clone();
    let (status, body) = http_get(running.http, "/readyz").await;
    assert_eq!(status, 200);
    assert_eq!(body, "ready");
    let (status, body) = http_get(running.http, "/context").await;
    assert_eq!(status, 200);
    assert_eq!(body, "context-ok");
    let (status, body) = http_get(running.http, "/metrics").await;
    assert_eq!(status, 200);
    assert!(body.contains("kxed_fabric_tell_ok_total"));
    assert!(body.contains("kxed_presence_uids"));
    assert!(body.contains("kxed_task_remote_reject_total"));
    assert!(body.contains("kxed_plugin_ready"));
    assert!(body.ends_with("kxed_test_metric 7\n"));

    ONCE_HITS.store(0, Ordering::SeqCst);
    ONCE_MARKERS.store(0, Ordering::SeqCst);
    app.emit(OnceEvent { marker: false })
        .await
        .expect("emit once");
    app.emit(OnceEvent { marker: true })
        .await
        .expect("emit marker");
    // 同一 handler 的投递按 emit 顺序串行执行：标记执行时，前一次 emit 的全部投递都已执行完。
    tokio::time::timeout(kxed_core::testing::EVENT_LIMIT, async {
        while ONCE_MARKERS.load(Ordering::SeqCst) == 0 {
            tokio::time::sleep(Duration::from_millis(1)).await;
        }
    })
    .await
    .expect("local event handler");
    assert_eq!(ONCE_HITS.load(Ordering::SeqCst), 1);

    PANIC_EVENT_HITS.store(0, Ordering::Release);
    app.emit(PanicThenContinue)
        .await
        .expect("first panic event");
    tokio::time::timeout(kxed_core::testing::EVENT_LIMIT, async {
        while PANIC_EVENT_HITS.load(Ordering::Acquire) != 1 {
            tokio::time::sleep(Duration::from_millis(5)).await;
        }
    })
    .await
    .expect("panicking Event handler did not run");
    app.emit(PanicThenContinue)
        .await
        .expect("second panic event");
    tokio::time::timeout(kxed_core::testing::EVENT_LIMIT, async {
        while PANIC_EVENT_HITS.load(Ordering::Acquire) != 2 {
            tokio::time::sleep(Duration::from_millis(5)).await;
        }
    })
    .await
    .expect("Event subscriber did not survive panic");
    let (status, metrics) = http_get(running.http, "/metrics").await;
    assert_eq!(status, 200);
    assert_eq!(metric_value(&metrics, "kxed_event_panic_total"), 1);
    assert_eq!(http_get(running.http, "/readyz").await.0, 200);

    SLOW_RELEASE.store(false, Ordering::Release);
    let mut busy = 0;
    for sequence in 0..300 {
        match app.emit(SlowEvent { sequence }).await {
            Ok(()) => {}
            Err(error) if error.reject() == Some(Reject::Busy) => busy += 1,
            Err(other) => panic!("emit slow event: {other:?}"),
        }
    }
    // 唯一的本机订阅者队列满、又没有对端时，emit 与多进程一样返回 Busy。
    assert!(busy > 0, "a full subscriber queue never surfaced as Busy");
    let (_, metrics) = http_get(running.http, "/metrics").await;
    let dropped = metric_value(
        &metrics,
        &format!(
            "kxed_event_drop_total{{name=\"{}\"}}",
            <SlowEvent as kxed::event::Event>::NAME
        ),
    );
    assert!(
        dropped > 0,
        "event mailbox never reported overflow: {metrics}"
    );
    SLOW_RELEASE.store(true, Ordering::Release);

    let ws_url = format!("ws://{}/socket", running.http);
    let (mut ws, _) = tokio_tungstenite::connect_async(ws_url)
        .await
        .expect("websocket connect");
    let first = ws.next().await.unwrap().unwrap();
    assert!(first.is_text());
    let json: serde_json::Value = serde_json::from_str(first.to_text().unwrap()).unwrap();
    assert_eq!(json["kind"], "Notice");
    assert_eq!(json["body"]["value"], 1);
    let second = ws.next().await.unwrap().unwrap();
    assert_eq!(second.into_data().as_ref(), &[0xff, 0x00]);
    app.push(Uid(Bytes::from_static(WS_UID)), Notice { value: 4 })
        .await
        .expect("push websocket");
    let pushed = ws.next().await.unwrap().unwrap();
    let json: serde_json::Value = serde_json::from_str(pushed.to_text().unwrap()).unwrap();
    assert_eq!(json["body"]["value"], 4);

    let mut tcp_client = tokio::net::TcpStream::connect(running.tcp_addr("main").unwrap())
        .await
        .expect("tcp connect");
    let first = read_tcp_frame(&mut tcp_client).await;
    assert_eq!(
        kxed::__private::decode_payload::<Notice>(&first).unwrap(),
        Notice { value: 2 }
    );
    assert!(read_tcp_frame(&mut tcp_client).await.is_empty());
    app.push(Uid(Bytes::from_static(TCP_UID)), Notice { value: 5 })
        .await
        .expect("push tcp");
    let pushed = read_tcp_frame(&mut tcp_client).await;
    assert_eq!(
        kxed::__private::decode_payload::<Notice>(&pushed).unwrap(),
        Notice { value: 5 }
    );

    let udp_client = tokio::net::UdpSocket::bind("127.0.0.1:0")
        .await
        .expect("udp bind");
    udp_client
        .send_to(b"bind", running.udp_addr("main").unwrap())
        .await
        .expect("udp send");
    let reply = read_udp(&udp_client).await;
    assert_eq!(
        kxed::__private::decode_payload::<Notice>(&reply).unwrap(),
        Notice { value: 3 }
    );
    app.push(Uid(Bytes::from_static(UDP_UID)), Notice { value: 6 })
        .await
        .expect("push udp");
    let pushed = read_udp(&udp_client).await;
    assert_eq!(
        kxed::__private::decode_payload::<Notice>(&pushed).unwrap(),
        Notice { value: 6 }
    );
    udp_client
        .send_to(b"limit", running.udp_addr("main").unwrap())
        .await
        .expect("UDP limit probe");
    assert_eq!(read_udp(&udp_client).await, b"limited");

    ws.close(None).await.expect("close websocket");
    drop(ws);
    drop(tcp_client);
    wait_for_no_route(&app, WS_UID).await;
    wait_for_no_route(&app, TCP_UID).await;
    wait_for_no_route(&app, UDP_UID).await;

    let http = running.http;
    running.shutdown().await.expect("shutdown");
    tokio::time::timeout(kxed_core::testing::EVENT_LIMIT, async {
        loop {
            if tokio::net::TcpStream::connect(http).await.is_err() {
                break;
            }
            tokio::time::sleep(Duration::from_millis(10)).await;
        }
    })
    .await
    .expect("HTTP listener remained open after shutdown");
}
