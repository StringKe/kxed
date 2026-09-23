use super::*;

/// 跨节点 Dest::User push 构造的 Event 帧不预渲染 JSON。共享帧的进程级字节租约只领一次，
/// 所以 binary sink 先于 WebSocket sink 时，租约必须已经覆盖随后才渲染的 JSON。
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
