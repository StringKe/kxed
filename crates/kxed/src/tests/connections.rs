use super::*;

#[tokio::test]
async fn connection_count_tracks_stream_and_udp_mapping_lifecycle() {
    let mut config = InternalFabricConfig::with_ephemeral_ports().expect("config");
    config.capabilities = ProcessCapabilities::PUBLIC_CONNECTIONS;
    let runtime = boot_runtime(config, 1, Duration::from_millis(1), None)
        .await
        .expect("runtime");
    let (udp_out, mut udp_receiver) =
        DatagramSender::channel(runtime.process_outbound_bytes.clone());
    runtime.register_udp_out(udp_out).expect("UDP listener");
    assert_eq!(runtime.fabric.connection_count(), 0);
    let udp_target: SocketAddr = "127.0.0.1:32000".parse().unwrap();
    runtime
        .push_udp(0, udp_target, Bytes::from(vec![0_u8; MAX_UDP_PAYLOAD]))
        .expect("portable UDP maximum is accepted");
    assert_eq!(
        udp_receiver
            .receiver
            .try_recv()
            .expect("queued UDP maximum")
            .bytes
            .len(),
        MAX_UDP_PAYLOAD
    );
    assert_eq!(
        runtime.push_udp(0, udp_target, Bytes::from(vec![0_u8; MAX_UDP_PAYLOAD + 1])),
        Err(Reject::TooLarge)
    );
    assert_eq!(
        runtime.bind_udp(
            0,
            "127.0.0.1:31999".parse().unwrap(),
            Uid(Bytes::from(vec![
                0_u8;
                kxed_runtime::presence::MAX_UID_BYTES + 1
            ]))
        ),
        Err(Reject::TooLarge)
    );
    assert!(runtime.udp_bindings.is_empty());
    assert!(runtime.child_tasks_are_empty());
    assert_eq!(runtime.fabric.connection_count(), 0);

    let (connection, _receiver) = new_connection(&runtime);
    assert_eq!(runtime.fabric.connection_count(), 1);
    connection.close().expect("close stream connection");
    assert_eq!(connection.send_bytes(Bytes::new()), Err(Reject::Closed));
    assert_eq!(runtime.fabric.connection_count(), 1);
    drop(connection);
    assert_eq!(runtime.fabric.connection_count(), 0);

    let src: SocketAddr = "127.0.0.1:32001".parse().unwrap();
    let first_uid = Uid(Bytes::from_static(b"first"));
    runtime
        .bind_udp(0, src, first_uid.clone())
        .expect("bind UDP mapping");
    assert_eq!(runtime.fabric.connection_count(), 1);
    runtime
        .presence
        .deliver_local(
            &first_uid,
            ClientFrame::event([0; 16], Bytes::from(vec![1_u8; MAX_UDP_PAYLOAD])),
        )
        .expect("typed UDP push at portable maximum");
    let pushed = tokio::time::timeout(kxed_core::testing::EVENT_LIMIT, udp_receiver.recv())
        .await
        .expect("typed UDP push relay timeout")
        .expect("typed UDP push relay");
    assert_eq!(pushed.bytes.len(), MAX_UDP_PAYLOAD);
    assert_eq!(
        runtime.presence.deliver_local(
            &first_uid,
            ClientFrame::event([0; 16], Bytes::from(vec![1_u8; MAX_UDP_PAYLOAD + 1]),)
        ),
        Err(Reject::TooLarge)
    );
    tokio::task::yield_now().await;
    assert!(udp_receiver.receiver.try_recv().is_err());
    runtime
        .bind_udp(0, src, Uid(Bytes::from_static(b"second")))
        .expect("rebind UDP mapping");
    assert_eq!(runtime.fabric.connection_count(), 1);
    tokio::time::sleep(Duration::from_millis(2)).await;
    runtime.expire_udp();
    assert_eq!(runtime.fabric.connection_count(), 0);

    runtime
        .bind_udp(0, src, Uid(Bytes::from_static(b"third")))
        .expect("bind UDP mapping before shutdown");
    assert_eq!(runtime.fabric.connection_count(), 1);
    runtime.clear_udp_bindings();
    assert_eq!(runtime.fabric.connection_count(), 0);
    assert_eq!(runtime.push_udp(0, src, Bytes::new()), Err(Reject::Closed));
    assert!(runtime.udp_out.read().is_empty());
    assert!(
        runtime
            .render_metrics()
            .contains("kxed_connection_registry_entries 0")
    );
    runtime.shutdown().await.expect("shutdown");
}

#[tokio::test]
async fn websocket_connection_inherits_upgrade_request_context() {
    let runtime = boot_runtime(
        InternalFabricConfig::with_ephemeral_ports().expect("config"),
        1,
        Duration::from_secs(30),
        None,
    )
    .await
    .expect("runtime");
    let request = RequestContext::new("upgrade", runtime.plugin_state.clone());
    let guard = GuardName::new("user").expect("guard");
    let identity = Arc::new(Identity::new(guard, "subject", "test").expect("identity"));
    request
        .set_identity(identity.clone())
        .expect("set upgrade identity");
    let (connection, _receiver) =
        create_connection(&runtime, ConnectionWire::WebSocket, Some(request.clone()));

    assert_eq!(
        connection
            .request_context()
            .expect("WebSocket request context")
            .request_id(),
        "upgrade"
    );
    assert!(Arc::ptr_eq(
        &connection
            .request_context()
            .and_then(RequestContext::identity)
            .expect("WebSocket identity"),
        &identity
    ));
    assert!(connection.app().state::<ConfigRepository>().is_some());
    assert!(Arc::ptr_eq(
        &connection.app().identity().expect("app identity"),
        &identity
    ));

    drop(connection);
    runtime.shutdown().await.expect("shutdown");
}

#[tokio::test(flavor = "multi_thread", worker_threads = 4)]
async fn concurrent_udp_binding_and_expiry_leave_no_connection_count_after_shutdown() {
    let runtime = boot_runtime(
        InternalFabricConfig::with_ephemeral_ports().unwrap(),
        1,
        Duration::from_nanos(1),
        None,
    )
    .await
    .unwrap();
    let (sender, _receiver) = DatagramSender::channel(runtime.process_outbound_bytes.clone());
    runtime.register_udp_out(sender).expect("UDP listener");
    let finished = std::sync::atomic::AtomicBool::new(false);
    std::thread::scope(|scope| {
        let expiry = scope.spawn(|| {
            while !finished.load(Ordering::Acquire) {
                runtime.expire_udp();
                std::thread::yield_now();
            }
        });
        let binders = (0..4)
            .map(|index| {
                let runtime = &runtime;
                scope.spawn(move || {
                    let src: SocketAddr = format!("127.0.0.1:{}", 32_100 + index).parse().unwrap();
                    let uid = Uid(Bytes::from(format!("udp-expiry-{index}")));
                    for _ in 0..2_000 {
                        runtime.bind_udp(0, src, uid.clone()).unwrap();
                        std::thread::yield_now();
                    }
                })
            })
            .collect::<Vec<_>>();
        let outcomes = binders
            .into_iter()
            .map(|binder| binder.join())
            .collect::<Vec<_>>();
        finished.store(true, Ordering::Release);
        expiry.join().unwrap();
        for outcome in outcomes {
            outcome.unwrap();
        }
    });

    runtime.clear_udp_bindings();
    assert!(runtime.udp_bindings.is_empty());
    assert_eq!(runtime.fabric.connection_count(), 0);
    assert!(
        runtime
            .render_metrics()
            .contains("kxed_connection_registry_entries 0")
    );
    runtime.shutdown().await.unwrap();
}

#[tokio::test]
async fn non_http_connection_has_no_request_identity() {
    let runtime = boot_runtime(
        InternalFabricConfig::with_ephemeral_ports().expect("config"),
        1,
        Duration::from_secs(30),
        None,
    )
    .await
    .expect("runtime");
    let (connection, _receiver) = create_connection(&runtime, ConnectionWire::Binary, None);

    assert!(connection.request_context().is_none());
    assert!(connection.app().identity().is_none());
    assert!(connection.app().state::<ConfigRepository>().is_some());

    drop(connection);
    runtime.shutdown().await.expect("shutdown");
}

#[tokio::test]
async fn oversized_websocket_json_only_skips_the_websocket_sink_of_a_shared_uid() {
    let config = InternalFabricConfig::with_ephemeral_ports().expect("config");
    let runtime = boot_runtime(config, 1, Duration::from_secs(30), None)
        .await
        .expect("runtime");
    let uid = Uid(Bytes::from_static(b"mixed-wire-uid"));
    let (ws, mut ws_receiver) = new_ws_connection(&runtime);
    let (binary, mut binary_receiver) = new_connection(&runtime);
    ws.bind(uid.clone()).expect("bind WebSocket");
    binary.bind(uid.clone()).expect("bind binary connection");

    let event = JsonExpansionProbe {
        payload: "\"\\".repeat(20_000),
    };
    let encoded = kxed_runtime::event::payload_bytes(&event).expect("cbor");
    let drops_before = runtime.presence.conns.wire_drop_total();
    assert_eq!(
        runtime
            .presence
            .deliver_local(&uid, event_frame(&event).expect("portable Event frame")),
        Err(Reject::TooLarge)
    );
    assert_eq!(runtime.presence.conns.wire_drop_total(), drops_before + 1);
    let ClientFrame::Event { body, .. } = binary_receiver.try_recv().expect("binary uid frame")
    else {
        panic!("binary connection did not receive a typed Event");
    };
    assert_eq!(body, encoded);
    assert!(ws_receiver.try_recv().is_err());

    ws.close().expect("close WebSocket");
    binary.close().expect("close binary connection");
    runtime.shutdown().await.expect("shutdown");
}

#[tokio::test]
async fn waiting_websocket_send_is_bounded_by_the_connection_window() {
    let config = InternalFabricConfig::with_ephemeral_ports().expect("config");
    let runtime = boot_runtime(config, 1, Duration::from_secs(30), None)
        .await
        .expect("runtime");
    let (ws, mut receiver) = new_ws_connection(&runtime);
    // 占满 1MiB 连接字节预算，等待型发送因此拿不到 permit。
    let filler = "f".repeat(crate::protocol::MAX_WEBSOCKET_PAYLOAD);
    while ws.inner.send_text(filler.clone().into()).is_ok() {}

    let started = std::time::Instant::now();
    assert_eq!(
        ws.inner.send_text_wait("blocked".into()).await,
        Err(Reject::Busy)
    );
    let elapsed = started.elapsed();
    // 接收端从不读取，send_text_wait 能返回 Busy 只可能是等待期限到期。
    assert!(
        elapsed >= ConnInner::SEND_WAIT_LIMIT,
        "waiting send gave up before its limit: {elapsed:?}"
    );

    ws.close().expect("close WebSocket");
    assert_eq!(
        ws.inner.send_text_wait("terminated".into()).await,
        Err(Reject::Closed)
    );
    while receiver.try_recv_websocket_text().is_ok() {}
    runtime.shutdown().await.expect("shutdown");
}

#[tokio::test]
async fn websocket_text_reaches_the_writer_as_the_same_allocation_and_keeps_the_frame_limit() {
    let config = InternalFabricConfig::with_ephemeral_ports().expect("config");
    let runtime = boot_runtime(config, 1, Duration::from_secs(30), None)
        .await
        .expect("runtime");
    let (ws, mut receiver) = new_ws_connection(&runtime);
    let limit = crate::protocol::MAX_WEBSOCKET_PAYLOAD;
    let text = kxed_core::http::ws::Utf8Bytes::from("t".repeat(limit));
    let sent = text.as_str().as_ptr();
    ws.inner
        .send_text(text)
        .expect("frame at the limit is accepted");
    let received = receiver.try_recv_websocket_text().expect("queued text");
    assert_eq!((received.len(), received.as_str().as_ptr()), (limit, sent));
    assert_eq!(
        ws.inner.send_text("t".repeat(limit + 1).into()),
        Err(Reject::TooLarge)
    );
    assert!(receiver.try_recv_websocket_text().is_err());
    runtime.shutdown().await.expect("shutdown");
}
