use super::*;

/// 跨节点 Dest::User push 构造的 Event 帧不预渲染 JSON；共享帧的进程级字节租约只领一次，所以 binary sink 先于 WebSocket sink 时，租约必须已经覆盖随后才渲染的 JSON。
#[tokio::test]
async fn mixed_wire_fanout_charges_json_to_the_process_budget() {
    let event = JsonExpansionProbe {
        payload: "\"\\".repeat(1_000),
    };
    let measured = event_frame(&event).expect("portable Event frame");
    let body_bytes = match &measured {
        ClientFrame::Event { body, .. } => body.len(),
        ClientFrame::Bytes(_) => unreachable!("event_frame builds a typed Event"),
    };
    let json_bytes = event_json_bytes(&measured).expect("WebSocket JSON").len();
    assert!(json_bytes > body_bytes);

    let config = InternalFabricConfig::with_ephemeral_ports().expect("config");
    let runtime = boot_runtime(config, 1, Duration::from_secs(30), None)
        .await
        .expect("runtime");

    for (uid, binary_first) in [
        (Uid(Bytes::from_static(b"binary-then-ws")), true),
        (Uid(Bytes::from_static(b"ws-then-binary")), false),
    ] {
        let (binary, mut binary_receiver) = new_connection(&runtime);
        let (websocket, mut websocket_receiver) = new_ws_connection(&runtime);
        if binary_first {
            binary.bind(uid.clone()).expect("bind binary connection");
            websocket.bind(uid.clone()).expect("bind WebSocket");
        } else {
            websocket.bind(uid.clone()).expect("bind WebSocket");
            binary.bind(uid.clone()).expect("bind binary connection");
        }

        let before = runtime.process_outbound_bytes.available_permits();
        runtime
            .presence
            .deliver_local(&uid, event_frame(&event).expect("portable Event frame"))
            .expect("fan-out is admitted");
        assert_eq!(
            before - runtime.process_outbound_bytes.available_permits(),
            body_bytes + json_bytes,
            "binding order must not change the retained byte lease"
        );

        drop(binary_receiver.try_recv().expect("binary fan-out frame"));
        drop(
            websocket_receiver
                .try_recv()
                .expect("WebSocket fan-out frame"),
        );
        assert_eq!(
            runtime.process_outbound_bytes.available_permits(),
            before,
            "one fan-out retains one lease and releases it exactly once"
        );

        binary.close().expect("close binary connection");
        websocket.close().expect("close WebSocket");
    }

    runtime.shutdown().await.expect("shutdown");
}

/// 每连接 1MiB 预算远小于进程 64MiB，填满进程预算需要跨几十条连接；之后新连接即使自身预算为空也必须被拒。
#[tokio::test]
async fn process_outbound_budget_rejects_a_fresh_connection_and_recovers_after_drain() {
    let config = InternalFabricConfig::with_ephemeral_ports().expect("config");
    let runtime = boot_runtime(config, 1, Duration::from_secs(30), None)
        .await
        .expect("runtime");
    let payload = || Bytes::from(vec![0_u8; kxed_runtime::fabric::MAX_PAYLOAD]);
    let before = runtime.process_outbound_bytes.available_permits();
    assert_eq!(before, PROCESS_OUTBOUND_BYTE_CAPACITY);

    let mut connections = Vec::new();
    let mut admitted = 0_usize;
    loop {
        let (context, receiver) = new_connection(&runtime);
        let mut sent = 0_usize;
        while context.send_bytes(payload()).is_ok() {
            sent += 1;
        }
        connections.push((context, receiver));
        admitted += sent;
        if sent == 0 {
            break;
        }
    }
    let frame_bytes = (before - runtime.process_outbound_bytes.available_permits()) / admitted;
    assert!(frame_bytes >= kxed_runtime::fabric::MAX_PAYLOAD);
    assert_eq!(admitted, PROCESS_OUTBOUND_BYTE_CAPACITY / frame_bytes);
    assert!(connections.len() > PROCESS_OUTBOUND_BYTE_CAPACITY / CONNECTION_OUTBOUND_BYTE_CAPACITY);
    let (fresh, _) = connections.last().expect("fresh connection");
    assert_eq!(fresh.send_bytes(payload()), Err(Reject::Busy));

    drop(
        connections[0]
            .1
            .try_recv()
            .expect("release one retained frame"),
    );
    let (fresh, _) = connections.last().expect("fresh connection");
    fresh
        .send_bytes(payload())
        .expect("released process bytes admit the fresh connection");

    for (_, receiver) in &mut connections {
        while let Ok(frame) = receiver.try_recv() {
            drop(frame);
        }
    }
    assert_eq!(runtime.process_outbound_bytes.available_permits(), before);
    for (context, _) in &connections {
        context.close().expect("close connection");
    }
    runtime.shutdown().await.expect("shutdown");
}

/// 足够多条不读的连接各自想排满 1MiB，总量超过进程预算；进入保留区后积压已达公平份额的连接被拒，新连接与积压少的连接仍能入队，而不是全进程 Busy。
#[tokio::test]
async fn saturating_slow_readers_cannot_keep_a_fresh_connection_busy() {
    let config = InternalFabricConfig::with_ephemeral_ports().expect("config");
    let runtime = boot_runtime(config, 1, Duration::from_secs(30), None)
        .await
        .expect("runtime");
    let payload = || Bytes::from(vec![0_u8; kxed_runtime::fabric::MAX_PAYLOAD]);
    let before = runtime.process_outbound_bytes.available_permits();

    let (probe, mut probe_receiver) = new_connection(&runtime);
    while probe.send_bytes(payload()).is_ok() {}
    let per_connection = before - runtime.process_outbound_bytes.available_permits();
    while let Ok(frame) = probe_receiver.try_recv() {
        drop(frame);
    }
    let slow_readers = PROCESS_OUTBOUND_BYTE_CAPACITY.div_ceil(per_connection);

    let mut connections = Vec::new();
    for _ in 0..slow_readers {
        let (context, receiver) = new_connection(&runtime);
        while context.send_bytes(payload()).is_ok() {}
        connections.push((context, receiver));
    }
    assert!(
        runtime.process_outbound_bytes.available_permits() >= per_connection,
        "heavy backlogs must stop at the fair share once the reserve is reached"
    );
    probe
        .send_bytes(payload())
        .expect("a connection without backlog is admitted");
    let (fresh, _fresh_receiver) = new_connection(&runtime);
    fresh
        .send_bytes(payload())
        .expect("a fresh connection is admitted");
    let (heavy, _) = connections.last().expect("last slow reader");
    assert_eq!(heavy.send_bytes(payload()), Err(Reject::Busy));

    for (context, _) in &connections {
        context.close().expect("close connection");
    }
    probe.close().expect("close probe");
    fresh.close().expect("close fresh connection");
    runtime.shutdown().await.expect("shutdown");
}
