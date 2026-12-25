use super::*;

async fn udp_runtime() -> Arc<Runtime> {
    let runtime = boot_runtime(
        InternalFabricConfig::with_ephemeral_ports().expect("config"),
        1,
        Duration::from_secs(30),
        None,
    )
    .await
    .expect("runtime");
    let (udp_out, _receiver) = DatagramSender::channel(runtime.process_outbound_bytes.clone());
    runtime.register_udp_out(udp_out).expect("UDP listener");
    runtime
}

#[tokio::test]
async fn udp_listener_overflow_returns_an_error_without_registering_a_sender() {
    let runtime = udp_runtime().await;
    {
        let mut senders = runtime.udp_out.write();
        let sender = senders[0].clone();
        senders.resize(usize::from(u16::MAX), sender);
    }
    let (last, _last_receiver) = DatagramSender::channel(runtime.process_outbound_bytes.clone());
    assert_eq!(runtime.register_udp_out(last), Ok(u16::MAX));
    let (overflow, _overflow_receiver) =
        DatagramSender::channel(runtime.process_outbound_bytes.clone());
    assert_eq!(
        runtime.register_udp_out(overflow),
        Err("UDP listener count exceeds 65536")
    );
    assert_eq!(runtime.udp_out.read().len(), usize::from(u16::MAX) + 1);
    runtime.shutdown().await.expect("shutdown");
}

#[tokio::test]
async fn repeated_udp_bind_of_same_uid_does_not_republish_presence() {
    let runtime = udp_runtime().await;
    let src: SocketAddr = "127.0.0.1:32201".parse().unwrap();
    let uid = Uid(Bytes::from_static(b"udp-repeat"));
    runtime.bind_udp(0, src, uid.clone()).expect("first bind");
    let route = runtime.fabric.presence().get(&uid).expect("route");

    for _ in 0..3 {
        runtime.bind_udp(0, src, uid.clone()).expect("repeat bind");
    }
    assert_eq!(runtime.fabric.presence().get(&uid), Some(route));
    assert_eq!(runtime.fabric.connection_count(), 1);

    let other = Uid(Bytes::from_static(b"udp-other"));
    runtime
        .bind_udp(0, src, other.clone())
        .expect("rebind other uid");
    assert!(runtime.fabric.presence().get(&other).is_some());
    assert!(runtime.fabric.presence().get(&uid).is_none());
    assert_eq!(runtime.fabric.connection_count(), 1);

    runtime.clear_udp_bindings();
    runtime.shutdown().await.expect("shutdown");
}

#[tokio::test]
async fn preempted_udp_binding_is_released_by_next_datagram_instead_of_renewed() {
    let runtime = udp_runtime().await;
    runtime.presence.set_single_connection(true);
    let src: SocketAddr = "127.0.0.1:32202".parse().unwrap();
    let uid = Uid(Bytes::from_static(b"udp-preempted"));
    runtime.bind_udp(0, src, uid.clone()).expect("UDP bind");
    let udp_route = runtime.fabric.presence().get(&uid).expect("UDP route");

    let (stream, _receiver) = new_connection(&runtime);
    stream.bind(uid.clone()).expect("stream login preempts UDP");
    assert_eq!(runtime.fabric.connection_count(), 2);

    runtime.touch_udp(0, src);
    assert!(runtime.udp_bindings.is_empty());
    assert_eq!(runtime.fabric.connection_count(), 1);
    assert!(
        runtime
            .render_metrics()
            .contains("kxed_connection_registry_entries 1")
    );

    runtime
        .bind_udp(0, src, uid.clone())
        .expect("UDP login again");
    let rebound = runtime.fabric.presence().get(&uid).expect("rebound route");
    assert!(
        rebound.seq > udp_route.seq,
        "被抢占后的同 uid bind 是新登录，必须重新发布 route"
    );
    assert_eq!(runtime.fabric.connection_count(), 2);

    drop(stream);
    runtime.clear_udp_bindings();
    runtime.shutdown().await.expect("shutdown");
}

fn udp_source(index: usize) -> SocketAddr {
    SocketAddr::from(([127, 1, (index >> 8) as u8, index as u8], 40_000))
}

fn udp_uid(index: usize) -> Uid {
    Uid(Bytes::from(format!("udp-capacity-{index}")))
}

/// 容量只按新地址计数：满载时新地址被拒，已登记地址换 uid 仍可重绑；被抢占的地址再发包即释放一个名额。
#[tokio::test]
async fn udp_bindings_admit_exactly_their_capacity_and_free_a_slot_on_eviction() {
    const CAPACITY: usize = 4096;
    let runtime = udp_runtime().await;
    runtime.presence.set_single_connection(true);
    for index in 0..CAPACITY {
        runtime
            .bind_udp(0, udp_source(index), udp_uid(index))
            .expect("bind within the UDP binding capacity");
    }
    assert_eq!(runtime.fabric.connection_count(), CAPACITY as u64);
    let overflow = udp_source(CAPACITY);
    assert_eq!(
        runtime.bind_udp(0, overflow, udp_uid(CAPACITY)),
        Err(Reject::Busy)
    );
    let metrics = runtime.render_metrics();
    assert!(metrics.contains(&format!("kxed_udp_bindings {CAPACITY}\n")));
    assert!(metrics.contains("kxed_udp_binding_admission_reject_total{reason=\"capacity\"} 1"));
    assert!(runtime.fabric.presence().get(&udp_uid(CAPACITY)).is_none());

    runtime
        .bind_udp(
            0,
            udp_source(1),
            Uid(Bytes::from_static(b"udp-capacity-rebind")),
        )
        .expect("an existing address rebinds without a new slot");

    let (stream, _receiver) = new_connection(&runtime);
    stream
        .bind(udp_uid(0))
        .expect("stream login preempts the UDP binding");
    runtime.touch_udp(0, udp_source(0));
    runtime
        .bind_udp(0, overflow, udp_uid(CAPACITY))
        .expect("the evicted address frees one slot");
    assert_eq!(
        runtime.bind_udp(0, udp_source(CAPACITY + 1), udp_uid(CAPACITY + 1)),
        Err(Reject::Busy)
    );

    drop(stream);
    runtime.clear_udp_bindings();
    assert!(runtime.udp_bindings.is_empty());
    runtime.shutdown().await.expect("shutdown");
}

#[tokio::test]
async fn udp_binding_capacity_follows_server_udp_max_bindings() {
    let transport = TransportLimits {
        udp_max_bindings: 2,
        ..TransportLimits::default()
    };
    let config = InternalFabricConfig::with_ephemeral_ports().expect("config");
    let runtime = boot_runtime_with(config, transport, None)
        .await
        .expect("runtime");
    let (udp_out, _receiver) = DatagramSender::channel(runtime.process_outbound_bytes.clone());
    runtime.register_udp_out(udp_out).expect("UDP listener");
    for index in 0..2 {
        runtime
            .bind_udp(0, udp_source(index), udp_uid(index))
            .expect("bind within the configured capacity");
    }
    assert_eq!(
        runtime.bind_udp(0, udp_source(2), udp_uid(2)),
        Err(Reject::Busy)
    );
    assert!(
        runtime
            .render_metrics()
            .contains("kxed_udp_binding_limit 2\n")
    );
    runtime.clear_udp_bindings();
    runtime.shutdown().await.expect("shutdown");
}
