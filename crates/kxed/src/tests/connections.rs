#[tokio::test]
async fn connection_count_tracks_stream_and_udp_mapping_lifecycle() {
    let mut config = InternalFabricConfig::with_ephemeral_ports().expect("config");
    config.capabilities = NodeCapabilities::PUBLIC_CONNECTIONS;
    let runtime = boot_runtime(config, 1, Duration::from_millis(1), None)
        .await
        .expect("runtime");
    let (udp_out, mut udp_receiver) =
        DatagramSender::channel(runtime.process_outbound_bytes.clone());
    runtime.udp_out.store(Some(Arc::new(udp_out)));
    assert_eq!(runtime.fabric.connection_count(), 0);
    let udp_target: SocketAddr = "127.0.0.1:32000".parse().unwrap();
    runtime
        .push_udp(udp_target, Bytes::from(vec![0_u8; MAX_UDP_PAYLOAD]))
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
        runtime.push_udp(udp_target, Bytes::from(vec![0_u8; MAX_UDP_PAYLOAD + 1])),
        Err(Reject::TooLarge)
    );
    assert_eq!(
        runtime.bind_udp(
            "127.0.0.1:31999".parse().unwrap(),
            Uid(Bytes::from(vec![0_u8; kxed_presence::MAX_UID_BYTES + 1]))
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
        .bind_udp(src, first_uid.clone())
        .expect("bind UDP mapping");
    assert_eq!(runtime.fabric.connection_count(), 1);
    runtime
        .presence
        .deliver_local(
            &first_uid,
            ClientFrame::event([0; 16], Bytes::from(vec![1_u8; MAX_UDP_PAYLOAD])),
        )
        .expect("typed UDP push at portable maximum");
    let pushed = tokio::time::timeout(Duration::from_secs(1), udp_receiver.recv())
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
        .bind_udp(src, Uid(Bytes::from_static(b"second")))
        .expect("rebind UDP mapping");
    assert_eq!(runtime.fabric.connection_count(), 1);
    tokio::time::sleep(Duration::from_millis(2)).await;
    runtime.expire_udp();
    assert_eq!(runtime.fabric.connection_count(), 0);

    runtime
        .bind_udp(src, Uid(Bytes::from_static(b"third")))
        .expect("bind UDP mapping before shutdown");
    assert_eq!(runtime.fabric.connection_count(), 1);
    runtime.clear_udp_bindings();
    assert_eq!(runtime.fabric.connection_count(), 0);
    assert_eq!(runtime.push_udp(src, Bytes::new()), Err(Reject::Closed));
    assert!(runtime.udp_out.load_full().is_none());
    assert!(runtime.render_metrics().contains("kxed_connections 0"));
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
    let identity = Arc::new(Identity::new("subject", "test").expect("identity"));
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
        &connection.identity().expect("WebSocket identity"),
        &identity
    ));
    assert!(connection.state::<ConfigRepository>().is_some());

    drop(connection);
    runtime.shutdown().await.expect("shutdown");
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
    assert!(connection.identity().is_none());
    assert!(connection.state::<ConfigRepository>().is_none());

    drop(connection);
    runtime.shutdown().await.expect("shutdown");
}
