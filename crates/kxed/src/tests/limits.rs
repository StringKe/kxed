use super::*;

#[tokio::test]
async fn connection_payload_limit_is_checked_before_enqueue() {
    let config = InternalFabricConfig::with_ephemeral_ports().expect("config");
    let runtime = boot_runtime(config, 1, Duration::from_secs(30), None)
        .await
        .expect("runtime");
    let (context, mut receiver) = new_connection(&runtime);
    context
        .send_bytes(Bytes::from(vec![0_u8; kxed_runtime::fabric::MAX_PAYLOAD]))
        .expect("64KiB is allowed");
    assert_eq!(
        receiver.try_recv().expect("boundary frame"),
        ClientFrame::Bytes(Bytes::from(vec![0_u8; kxed_runtime::fabric::MAX_PAYLOAD]))
    );
    assert_eq!(
        context.send_bytes(Bytes::from(vec![
            0_u8;
            kxed_runtime::fabric::MAX_PAYLOAD + 1
        ])),
        Err(Reject::TooLarge)
    );
    assert!(receiver.try_recv().is_err());
    runtime.shutdown().await.expect("shutdown");
}

#[tokio::test]
async fn websocket_portable_event_budgets_all_retained_bytes_once_per_fanout() {
    let config = InternalFabricConfig::with_ephemeral_ports().expect("config");
    let runtime = boot_runtime(config, 1, Duration::from_secs(30), None)
        .await
        .expect("runtime");
    let uid = Uid(Bytes::from_static(b"retained-budget"));
    let (first, mut first_receiver) = new_ws_connection(&runtime);
    let (second, mut second_receiver) = new_ws_connection(&runtime);
    first.bind(uid.clone()).expect("bind first WebSocket");
    second.bind(uid.clone()).expect("bind second WebSocket");

    let frame = websocket_event_frame(&RetainedBudgetProbe).expect("portable Event");
    let body_bytes = match &frame {
        ClientFrame::Event { body, .. } => body.len(),
        ClientFrame::Bytes(_) => unreachable!(),
    };
    let json_bytes = event_json_bytes(&frame).expect("WebSocket JSON").len();
    let retained_bytes = body_bytes + json_bytes;
    assert!(body_bytes >= 60 * 1024);
    assert!(json_bytes < 128);
    let process_before = runtime.process_outbound_bytes.available_permits();

    runtime
        .presence
        .deliver_local(&uid, frame)
        .expect("fan-out is admitted");
    assert_eq!(
        process_before - runtime.process_outbound_bytes.available_permits(),
        retained_bytes
    );
    drop(first_receiver.try_recv().expect("first fan-out frame"));
    drop(second_receiver.try_recv().expect("second fan-out frame"));
    assert_eq!(
        runtime.process_outbound_bytes.available_permits(),
        process_before
    );

    second.unbind().expect("unbind second WebSocket");
    let admitted = CONNECTION_OUTBOUND_BYTE_CAPACITY / retained_bytes;
    assert!(admitted < CONNECTION_OUTBOUND_CAPACITY);
    for _ in 0..admitted {
        runtime
            .presence
            .deliver_local(
                &uid,
                websocket_event_frame(&RetainedBudgetProbe).expect("portable Event"),
            )
            .expect("frame within retained-byte budget");
    }
    assert_eq!(
        runtime.presence.deliver_local(
            &uid,
            websocket_event_frame(&RetainedBudgetProbe).expect("portable Event"),
        ),
        Err(Reject::Busy)
    );
    drop(first_receiver.try_recv().expect("release one frame"));
    runtime
        .presence
        .deliver_local(
            &uid,
            websocket_event_frame(&RetainedBudgetProbe).expect("portable Event"),
        )
        .expect("released permits admit the next frame");

    while let Ok(frame) = first_receiver.try_recv() {
        drop(frame);
    }
    assert_eq!(
        runtime.process_outbound_bytes.available_permits(),
        process_before
    );
    first.close().expect("close first WebSocket");
    second.close().expect("close second WebSocket");
    runtime.shutdown().await.expect("shutdown");
}

#[tokio::test]
async fn websocket_text_is_validated_once_per_shared_frame() {
    let _probe_guard = TOPIC_WIRE_PROBE_TEST.lock().await;
    let config = InternalFabricConfig::with_ephemeral_ports().expect("config");
    let runtime = boot_runtime(config, 1, Duration::from_secs(30), None)
        .await
        .expect("runtime");
    let (direct, mut direct_receiver) = new_ws_connection(&runtime);
    direct.send(TopicWireProbe).expect("direct WebSocket send");
    let direct_text = direct_receiver
        .try_recv_websocket_text()
        .expect("validated local text");
    let direct_json: serde_json::Value =
        serde_json::from_str(direct_text.as_str()).expect("direct JSON");
    assert_eq!(direct_json["kind"], TopicWireProbe::NAME);
    assert_eq!(direct_json["body"], 1);

    let uid = Uid(Bytes::from_static(b"utf8-cache"));
    let (first, mut first_receiver) = new_ws_connection(&runtime);
    let (second, mut second_receiver) = new_ws_connection(&runtime);
    first.bind(uid.clone()).expect("bind first WebSocket");
    second.bind(uid.clone()).expect("bind second WebSocket");
    let valid = ClientFrame::event_with_websocket(
        UTF8_PROBE_CODEC,
        Bytes::from_static(b"portable"),
        Bytes::from_static(br#"{"kind":"probe","body":1}"#),
    );
    UTF8_PROBE_VALIDATIONS.store(0, Ordering::Relaxed);
    runtime
        .presence
        .deliver_local(&uid, valid)
        .expect("shared text fan-out");
    assert_eq!(UTF8_PROBE_VALIDATIONS.load(Ordering::Relaxed), 1);
    for frame in [
        first_receiver.try_recv().expect("first shared frame"),
        second_receiver.try_recv().expect("second shared frame"),
    ] {
        assert_eq!(event_websocket_text(&frame).expect("cached text").len(), 25);
    }
    assert_eq!(UTF8_PROBE_VALIDATIONS.load(Ordering::Relaxed), 1);

    let invalid = ClientFrame::event_with_websocket(
        UTF8_PROBE_CODEC,
        Bytes::from_static(b"portable"),
        Bytes::from_static(&[0xff]),
    );
    UTF8_PROBE_VALIDATIONS.store(0, Ordering::Relaxed);
    assert_eq!(
        runtime.presence.deliver_local(&uid, invalid),
        Err(Reject::Encode)
    );
    assert_eq!(UTF8_PROBE_VALIDATIONS.load(Ordering::Relaxed), 1);
    assert!(first_receiver.try_recv().is_err());
    assert!(second_receiver.try_recv().is_err());

    direct.close().expect("close direct WebSocket");
    first.close().expect("close first WebSocket");
    second.close().expect("close second WebSocket");
    runtime.shutdown().await.expect("shutdown");
}

#[tokio::test]
async fn websocket_uses_final_json_size_without_restricting_tcp_or_udp() {
    #[derive(Serialize)]
    struct JsonEnvelope<'a> {
        kind: &'a str,
        body: &'a JsonExpansionProbe,
    }

    let payload = "\"\\".repeat(20_000);
    let event = JsonExpansionProbe {
        payload: payload.clone(),
    };
    let encoded = kxed_runtime::event::payload_bytes(&event).expect("cbor");
    let json = serde_json::to_vec(&JsonEnvelope {
        kind: JsonExpansionProbe::NAME,
        body: &event,
    })
    .expect("unbounded JSON reference");
    assert!(encoded.len() <= kxed_runtime::fabric::MAX_PAYLOAD);
    assert!(encoded.len() <= MAX_UDP_PAYLOAD);
    assert!(json.len() > kxed_runtime::fabric::MAX_PAYLOAD);
    assert_eq!(
        event_json_result(JsonExpansionProbe::NAME, &event),
        Err(EventJsonError::TooLarge)
    );

    let config = InternalFabricConfig::with_ephemeral_ports().expect("config");
    let runtime = boot_runtime(config, 1, Duration::from_secs(30), None)
        .await
        .expect("runtime");
    let (ws, mut ws_receiver) = new_ws_connection(&runtime);
    assert_eq!(ws.send(event.clone()), Err(Reject::TooLarge));
    assert!(ws_receiver.try_recv().is_err());
    let uid = Uid(Bytes::from_static(b"json-expansion"));
    ws.bind(uid.clone()).expect("bind WebSocket context");
    let frame = event_frame(&event).expect("portable Event frame");
    assert_eq!(
        runtime.presence.deliver_local(&uid, frame.clone()),
        Err(Reject::TooLarge)
    );
    assert!(ws_receiver.try_recv().is_err());
    ws.join("json-expansion").expect("join WebSocket topic");
    assert_eq!(
        fanout_local(&runtime.topics, "json-expansion", frame),
        Err(Reject::TooLarge)
    );
    assert!(ws_receiver.try_recv().is_err());

    let (tcp, mut tcp_receiver) = new_connection(&runtime);
    tcp.send(event.clone())
        .expect("TCP accepts the binary body");
    let ClientFrame::Event { body, .. } = tcp_receiver.try_recv().expect("TCP event") else {
        panic!("TCP did not receive a typed Event");
    };
    assert_eq!(body, encoded);

    let (udp_out, mut udp_receiver) =
        DatagramSender::channel(runtime.process_outbound_bytes.clone());
    let listener = runtime.register_udp_out(udp_out).expect("UDP listener");
    let src = "127.0.0.1:32002".parse().unwrap();
    let inbound = Bytes::from(vec![0_u8; MAX_UDP_PAYLOAD]);
    let udp = crate::protocol::Udp::new(&runtime, listener, src, inbound);
    udp.reply(event).expect("UDP accepts the binary body");
    let datagram = udp_receiver.recv().await.expect("UDP event");
    assert_eq!(datagram.bytes.as_ref(), encoded.as_ref());

    ws.close().expect("close WebSocket context");
    tcp.close().expect("close TCP context");
    runtime.shutdown().await.expect("shutdown");
}

#[tokio::test]
async fn topic_wire_snapshot_updates_after_closed_websocket_prune() {
    let _probe_guard = TOPIC_WIRE_PROBE_TEST.lock().await;
    let config = InternalFabricConfig::with_ephemeral_ports().expect("config");
    let runtime = boot_runtime(config, 1, Duration::from_secs(30), None)
        .await
        .expect("runtime");
    let topic = TOPIC_COPY_PROBE;
    let (tcp, mut tcp_receiver) = new_connection(&runtime);
    let (ws, mut ws_receiver) = new_ws_connection(&runtime);
    tcp.join(topic).expect("join TCP topic");
    ws.join(topic).expect("join WebSocket topic");

    TOPIC_JSON_SERIALIZES.store(0, Ordering::Relaxed);
    TOPIC_BINARY_SERIALIZES.store(0, Ordering::Relaxed);
    TOPIC_COPY_PROBE_COPIES.store(0, Ordering::Relaxed);
    broadcast_with_runtime(&runtime, topic, &TopicWireProbe).expect("mixed topic broadcast");
    assert_eq!(TOPIC_JSON_SERIALIZES.load(Ordering::Relaxed), 1);
    assert_eq!(TOPIC_BINARY_SERIALIZES.load(Ordering::Relaxed), 1);
    assert_eq!(TOPIC_COPY_PROBE_COPIES.load(Ordering::Relaxed), 0);
    tcp_receiver.try_recv().expect("TCP topic frame");
    let ws_frame = ws_receiver.try_recv().expect("WebSocket topic frame");
    event_websocket_text(&ws_frame).expect("cached WebSocket text");

    drop(ws_receiver);
    broadcast_with_runtime(&runtime, topic, &TopicWireProbe).expect("closed sink prune");
    tcp_receiver.try_recv().expect("TCP frame during prune");
    TOPIC_JSON_SERIALIZES.store(0, Ordering::Relaxed);
    TOPIC_BINARY_SERIALIZES.store(0, Ordering::Relaxed);
    broadcast_with_runtime(&runtime, topic, &TopicWireProbe).expect("binary-only broadcast");
    assert_eq!(TOPIC_JSON_SERIALIZES.load(Ordering::Relaxed), 0);
    assert_eq!(TOPIC_BINARY_SERIALIZES.load(Ordering::Relaxed), 1);
    assert_eq!(TOPIC_COPY_PROBE_COPIES.load(Ordering::Relaxed), 0);
    tcp_receiver.try_recv().expect("binary-only topic frame");

    ws.leave(topic).expect("leave WebSocket topic");
    tcp.leave(topic).expect("leave TCP topic");
    broadcast_with_runtime(&runtime, topic, &TopicWireProbe).expect("remote-only broadcast");
    assert_eq!(TOPIC_COPY_PROBE_COPIES.load(Ordering::Relaxed), 1);

    drop(ws);
    drop(tcp);
    runtime.shutdown().await.expect("shutdown");
}

#[tokio::test]
async fn rejected_rebind_preserves_the_existing_uid() {
    let config = InternalFabricConfig::with_ephemeral_ports().expect("config");
    let runtime = boot_runtime(config, 1, Duration::from_secs(30), None)
        .await
        .expect("runtime");
    let (context, mut receiver) = new_connection(&runtime);
    let original = Uid(Bytes::from_static(b"original"));
    context.bind(original.clone()).expect("initial bind");
    let initial_route = runtime
        .presence
        .fabric
        .presence()
        .get(&original)
        .expect("initial presence route");
    context
        .bind(original.clone())
        .expect("same uid bind is idempotent");
    assert_eq!(
        runtime.presence.fabric.presence().get(&original),
        Some(initial_route)
    );

    let too_long = Uid(Bytes::from(vec![
        0_u8;
        kxed_runtime::presence::MAX_UID_BYTES + 1
    ]));
    assert_eq!(context.bind(too_long), Err(Reject::TooLarge));
    runtime
        .presence
        .deliver_local(&original, ClientFrame::Bytes(Bytes::from_static(&[7])))
        .expect("original uid remains bound");
    assert_eq!(
        receiver.try_recv().expect("original uid delivery"),
        ClientFrame::Bytes(Bytes::from_static(&[7]))
    );

    context.close().expect("close connection");
    runtime.shutdown().await.expect("shutdown");
}
