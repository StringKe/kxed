use super::*;

#[tokio::test]
async fn process_without_job_executor_rejects_misrouted_work() {
    let mut config = InternalFabricConfig::with_ephemeral_ports().expect("config");
    config.capabilities = ProcessCapabilities::PUBLIC_CONNECTIONS;
    let runtime = boot_runtime(config, 1, Duration::from_secs(30), None)
        .await
        .expect("runtime");
    let mailbox = AppMailbox {
        presence: runtime.presence.clone(),
        topics: runtime.topics.clone(),
        events: runtime.events.clone(),
        fabric: runtime.fabric.clone(),
        capabilities: runtime.capabilities,
        dispatch_load: runtime.dispatch_load.clone(),
        connection_push_rejects: runtime.connection_push_rejects.clone(),
        runtime: Arc::downgrade(&runtime),
    };
    assert_eq!(
        mailbox.route_tell(Envelope {
            id: 1,
            corr: 0,
            kind: 4300,
            dest: Dest::Local,
            payload: Bytes::new(),
            want_ack: false,
            source: None,
            source_generation: None,
            route_applied: false,
            trace: None,
        }),
        Err(Reject::NoRoute)
    );
    runtime.shutdown().await.expect("shutdown");
}

#[tokio::test]
async fn rejected_broadcast_skips_partial_count_and_mailbox_fanout_counts_it() {
    let config = InternalFabricConfig::with_ephemeral_ports().expect("config");
    let runtime = boot_runtime(config, 1, Duration::from_secs(30), None)
        .await
        .expect("runtime");
    let (context, _receiver) = new_connection(&runtime);
    context.join("busy").expect("join");
    for _ in 0..CONNECTION_OUTBOUND_CAPACITY {
        context
            .send_bytes(Bytes::from_static(b"full"))
            .expect("fill");
    }

    let tell_before = runtime.fabric.metrics().tell_ok_total();
    let partial_before = runtime.fabric.metrics().topic_partial_busy_total();
    assert_eq!(
        broadcast_with_runtime(&runtime, "busy", &BroadcastProbe),
        Err(kxed_runtime::presence::BroadcastError::Rejected(
            Reject::Busy
        ))
    );
    assert!(runtime.fabric.metrics().tell_ok_total() > tell_before);
    assert_eq!(
        runtime.fabric.metrics().topic_partial_busy_total(),
        partial_before
    );

    let mailbox = AppMailbox {
        presence: runtime.presence.clone(),
        topics: runtime.topics.clone(),
        events: runtime.events.clone(),
        fabric: runtime.fabric.clone(),
        capabilities: runtime.capabilities,
        dispatch_load: runtime.dispatch_load.clone(),
        connection_push_rejects: runtime.connection_push_rejects.clone(),
        runtime: Arc::downgrade(&runtime),
    };
    mailbox.on_tell(Envelope {
        id: 1,
        corr: 0,
        kind: KIND_BROADCAST,
        dest: Dest::Topic(TopicId(Bytes::from_static(b"busy"))),
        payload: event_frame(&BroadcastProbe).unwrap().encode().unwrap(),
        want_ack: false,
        source: None,
        source_generation: None,
        route_applied: false,
        trace: None,
    });
    assert_eq!(
        runtime.fabric.metrics().topic_partial_busy_total(),
        partial_before + 1
    );
    mailbox.on_tell(Envelope {
        id: 2,
        corr: 0,
        kind: KIND_CONNECTION_PUSH,
        dest: Dest::User(Uid(Bytes::from_static(b"missing"))),
        payload: event_frame(&BroadcastProbe).unwrap().encode().unwrap(),
        want_ack: false,
        source: None,
        source_generation: None,
        route_applied: false,
        trace: None,
    });
    assert_eq!(
        runtime
            .connection_push_rejects
            .no_route
            .load(Ordering::Relaxed),
        1
    );
    let metrics = runtime.render_metrics();
    assert!(metrics.contains("kxed_connection_push_reject_total{reason=\"no_route\"} 1"));
    assert!(metrics.contains("kxed_connection_push_reject_total{reason=\"encode\"} 0"));
    runtime.shutdown().await.expect("shutdown");
}

#[tokio::test]
async fn tagged_remote_events_keep_the_full_body_outside_the_codec_tag() {
    let config = InternalFabricConfig::with_ephemeral_ports().expect("config");
    let runtime = boot_runtime(config, 1, Duration::from_secs(30), None)
        .await
        .expect("runtime");
    let (context, mut receiver) = new_connection(&runtime);
    let uid = Uid(Bytes::from_static(b"tagged-event"));
    context.bind(uid.clone()).expect("bind");
    context.join("tagged-event").expect("join");
    let mailbox = AppMailbox {
        presence: runtime.presence.clone(),
        topics: runtime.topics.clone(),
        events: runtime.events.clone(),
        fabric: runtime.fabric.clone(),
        capabilities: runtime.capabilities,
        dispatch_load: runtime.dispatch_load.clone(),
        connection_push_rejects: runtime.connection_push_rejects.clone(),
        runtime: Arc::downgrade(&runtime),
    };
    let payload = Bytes::from(vec![9_u8; kxed_runtime::fabric::MAX_PAYLOAD]);
    let tag = u128::from_le_bytes([17_u8; 16]);
    mailbox.on_tell(Envelope {
        id: 1,
        corr: tag,
        kind: KIND_CONNECTION_EVENT,
        dest: Dest::User(uid),
        payload: payload.clone(),
        want_ack: false,
        source: None,
        source_generation: None,
        route_applied: false,
        trace: None,
    });
    assert_eq!(
        receiver.try_recv().expect("tagged push"),
        ClientFrame::event(tag.to_le_bytes(), payload.clone())
    );
    mailbox.on_tell(Envelope {
        id: 2,
        corr: tag,
        kind: KIND_BROADCAST_EVENT,
        dest: Dest::Topic(TopicId(Bytes::from_static(b"tagged-event"))),
        payload: payload.clone(),
        want_ack: false,
        source: None,
        source_generation: None,
        route_applied: false,
        trace: None,
    });
    assert_eq!(
        receiver.try_recv().expect("tagged broadcast"),
        ClientFrame::event(tag.to_le_bytes(), payload)
    );
    context.close().expect("close");
    runtime.shutdown().await.expect("shutdown");
}

#[tokio::test]
async fn queued_remote_events_do_not_pin_the_fabric_read_buffer() {
    let config = InternalFabricConfig::with_ephemeral_ports().expect("config");
    let runtime = boot_runtime(config, 1, Duration::from_secs(30), None)
        .await
        .expect("runtime");
    let (context, mut receiver) = new_connection(&runtime);
    let uid = Uid(Bytes::from_static(b"pinned-event"));
    context.bind(uid.clone()).expect("bind");
    context.join("pinned-event").expect("join");
    let mailbox = AppMailbox {
        presence: runtime.presence.clone(),
        topics: runtime.topics.clone(),
        events: runtime.events.clone(),
        fabric: runtime.fabric.clone(),
        capabilities: runtime.capabilities,
        dispatch_load: runtime.dispatch_load.clone(),
        connection_push_rejects: runtime.connection_push_rejects.clone(),
        runtime: Arc::downgrade(&runtime),
    };
    let read_buffer = Bytes::from(vec![3_u8; 64 * 1024]);
    let buffer = read_buffer.as_ptr_range();
    let deliveries = [
        (KIND_CONNECTION_EVENT, Dest::User(uid)),
        (
            KIND_BROADCAST_EVENT,
            Dest::Topic(TopicId(Bytes::from_static(b"pinned-event"))),
        ),
    ];
    for (id, (kind, dest)) in (1..).zip(deliveries) {
        mailbox.on_tell(Envelope {
            id,
            corr: 5,
            kind,
            dest,
            payload: read_buffer.slice(128..228),
            want_ack: false,
            source: None,
            source_generation: None,
            route_applied: false,
            trace: None,
        });
        let ClientFrame::Event { body, .. } = receiver.try_recv().expect("queued event") else {
            panic!("tagged tell must queue an event frame");
        };
        assert_eq!(body.as_ref(), &read_buffer[128..228]);
        assert!(
            !buffer.contains(&body.as_ptr()),
            "kind {kind} queued a slice of the read buffer"
        );
    }
    context.close().expect("close");
    runtime.shutdown().await.expect("shutdown");
}
