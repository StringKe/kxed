use super::*;
use kxed_runtime::task::AppCtxTasks as _;

#[derive(serde::Serialize, serde::Deserialize)]
struct EventScopeTask;

#[task(max_input = 32, max_result = 64)]
impl NormalTask for EventScopeTask {
    async fn run(self, _ctx: &TaskCtx) -> std::result::Result<(), String> {
        Ok(())
    }
}

#[tokio::test]
async fn event_handler_cannot_submit_a_task() {
    let service = TaskService::new(TaskSettings::default()).expect("task service");
    let state = kxed_core::plugin::AppState::with_framework_state(service).expect("app state");
    let app = AppCtx::new(state);
    let submitted =
        kxed_core::within_execution_origin(kxed_core::ExecutionOrigin::EventHandler, async {
            app.submit(EventScopeTask).await
        })
        .await;
    assert!(matches!(submitted, Err(TaskSubmitError::ForbiddenOrigin)));
    let service = app.state::<TaskService>().expect("task service");
    service.shutdown().await.expect("task shutdown");
}

#[tokio::test]
async fn topic_churn_defers_snapshot_entry_copies_and_reuses_sinks() {
    let _probe_guard = TOPIC_WIRE_PROBE_TEST.lock().await;
    let config = InternalFabricConfig::with_ephemeral_ports().expect("config");
    let runtime = boot_runtime(config, 1, Duration::from_secs(30), None)
        .await
        .expect("runtime");
    let topic = crate::topic::TOPIC_SNAPSHOT_COPY_PROBE;
    let (first, mut first_receiver) = new_connection(&runtime);
    first.join(topic).expect("first join");
    let held = runtime.topics.snapshot(topic);
    let stable = held.connections().values().next().unwrap().clone();

    crate::topic::TOPIC_SNAPSHOT_ENTRY_COPIES.store(0, Ordering::Relaxed);
    let (second, second_receiver) = new_connection(&runtime);
    second.join(topic).expect("transient join");
    second.leave(topic).expect("transient leave");
    assert_eq!(runtime.topics.snapshot(topic).connections().len(), 1);
    assert_eq!(
        crate::topic::TOPIC_SNAPSHOT_ENTRY_COPIES.load(Ordering::Relaxed),
        0
    );

    second.join(topic).expect("second join");
    let joined = runtime.topics.snapshot(topic);
    assert_eq!(joined.connections().len(), 2);
    assert!(
        joined
            .connections()
            .values()
            .any(|sink| Arc::ptr_eq(sink, &stable))
    );
    assert_eq!(
        crate::topic::TOPIC_SNAPSHOT_ENTRY_COPIES.load(Ordering::Relaxed),
        2
    );

    drop(second_receiver);
    fanout_local(
        &runtime.topics,
        topic,
        ClientFrame::Bytes(Bytes::from_static(b"probe")),
    )
    .expect("fanout with closed sink");
    first_receiver.try_recv().expect("live sink frame");
    assert_eq!(
        crate::topic::TOPIC_SNAPSHOT_ENTRY_COPIES.load(Ordering::Relaxed),
        2
    );
    let pruned = runtime.topics.snapshot(topic);
    assert_eq!(pruned.connections().len(), 1);
    assert!(Arc::ptr_eq(
        pruned.connections().values().next().unwrap(),
        &stable
    ));
    assert_eq!(
        crate::topic::TOPIC_SNAPSHOT_ENTRY_COPIES.load(Ordering::Relaxed),
        4
    );

    second.leave(topic).expect("closed leave");
    first.leave(topic).expect("first leave");
    runtime.shutdown().await.expect("shutdown");
}

#[tokio::test]
async fn oversized_websocket_json_keeps_binary_and_remote_topic_fanout() {
    let config = InternalFabricConfig::with_ephemeral_ports().expect("config");
    let runtime = boot_runtime(config, 1, Duration::from_secs(30), None)
        .await
        .expect("runtime");
    let (ws, mut ws_receiver) = new_ws_connection(&runtime);
    let (binary, mut binary_receiver) = new_connection(&runtime);
    ws.join("mixed-wire-topic").expect("WebSocket join");
    binary.join("mixed-wire-topic").expect("binary join");

    let event = JsonExpansionProbe {
        payload: "\"\\".repeat(20_000),
    };
    let encoded = kxed_runtime::event::payload_bytes(&event).expect("cbor");
    let tell_before = runtime.fabric.metrics().tell_ok_total();
    let partial_before = runtime.fabric.metrics().topic_partial_busy_total();
    // 部分投递与 emit 同口径返回 Ok，被拒的部分只体现在指标与 warn 里。
    assert_eq!(
        broadcast_with_runtime(&runtime, "mixed-wire-topic", &event),
        Ok(())
    );
    assert_eq!(
        runtime.fabric.metrics().topic_partial_busy_total(),
        partial_before + 1
    );
    assert!(runtime.fabric.metrics().tell_ok_total() > tell_before);
    let ClientFrame::Event { body, .. } = binary_receiver
        .try_recv()
        .expect("binary topic member frame")
    else {
        panic!("binary topic member did not receive a typed Event");
    };
    assert_eq!(body, encoded);
    assert!(ws_receiver.try_recv().is_err());
    assert!(
        runtime
            .render_metrics()
            .contains("kxed_topic_wire_drop_total 1")
    );

    ws.close().expect("close WebSocket");
    binary.close().expect("close binary connection");
    runtime.shutdown().await.expect("shutdown");
}

#[tokio::test]
async fn single_process_broadcast_with_one_busy_member_is_partial_and_counted() {
    let config = InternalFabricConfig::with_ephemeral_ports().expect("config");
    let runtime = boot_runtime(config, 1, Duration::from_secs(30), None)
        .await
        .expect("runtime");
    let topic = "partially-busy-topic";
    let (busy, _busy_receiver) = new_connection(&runtime);
    let (accepting, mut accepting_receiver) = new_connection(&runtime);
    busy.join(topic).expect("busy join");
    accepting.join(topic).expect("accepting join");
    for _ in 0..CONNECTION_OUTBOUND_CAPACITY {
        busy.send_bytes(Bytes::from_static(b"full")).expect("fill");
    }

    let partial_before = runtime.fabric.metrics().topic_partial_busy_total();
    assert_eq!(
        broadcast_with_runtime(&runtime, topic, &BroadcastProbe),
        Ok(())
    );
    assert_eq!(
        runtime.fabric.metrics().topic_partial_busy_total(),
        partial_before + 1
    );
    assert!(matches!(
        accepting_receiver.try_recv(),
        Ok(ClientFrame::Event { .. })
    ));

    busy.close().expect("close busy connection");
    accepting.close().expect("close accepting connection");
    runtime.shutdown().await.expect("shutdown");
}

/// 二进制载荷照常编码，只有 JSON 编码报错。
#[derive(Clone)]
struct JsonFuse;

impl serde::Serialize for JsonFuse {
    fn serialize<S: serde::Serializer>(
        &self,
        serializer: S,
    ) -> std::result::Result<S::Ok, S::Error> {
        if serializer.is_human_readable() {
            Err(serde::ser::Error::custom("json fuse"))
        } else {
            serializer.serialize_u8(0)
        }
    }
}

impl<'de> serde::Deserialize<'de> for JsonFuse {
    fn deserialize<D: serde::Deserializer<'de>>(decoder: D) -> std::result::Result<Self, D::Error> {
        <u8 as serde::Deserialize>::deserialize(decoder).map(|_| Self)
    }
}

#[event]
#[derive(Clone)]
struct JsonOnlyFailureProbe {
    fuse: JsonFuse,
}

#[tokio::test]
async fn websocket_json_encode_failure_rejects_the_whole_topic_broadcast() {
    let config = InternalFabricConfig::with_ephemeral_ports().expect("config");
    let runtime = boot_runtime(config, 1, Duration::from_secs(30), None)
        .await
        .expect("runtime");
    let topic = "json-encode-failure-topic";
    let (ws, mut ws_receiver) = new_ws_connection(&runtime);
    let (binary, mut binary_receiver) = new_connection(&runtime);
    ws.join(topic).expect("WebSocket join");
    binary.join(topic).expect("binary join");

    let tell_before = runtime.fabric.metrics().tell_ok_total();
    let event = JsonOnlyFailureProbe { fuse: JsonFuse };
    assert_eq!(
        broadcast_with_runtime(&runtime, topic, &event),
        Err(kxed_runtime::presence::BroadcastError::Rejected(
            Reject::Encode
        ))
    );
    assert!(binary_receiver.try_recv().is_err());
    assert!(ws_receiver.try_recv().is_err());
    assert_eq!(runtime.fabric.metrics().tell_ok_total(), tell_before);
    assert!(
        runtime
            .render_metrics()
            .contains("kxed_topic_wire_drop_total 0")
    );

    ws.close().expect("close WebSocket");
    binary.close().expect("close binary connection");
    runtime.shutdown().await.expect("shutdown");
}
