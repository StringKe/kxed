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
    runtime.udp_out.store(Some(Arc::new(udp_out)));
    runtime
}

#[tokio::test]
async fn repeated_udp_bind_of_same_uid_does_not_republish_presence() {
    let runtime = udp_runtime().await;
    let src: SocketAddr = "127.0.0.1:32201".parse().unwrap();
    let uid = Uid(Bytes::from_static(b"udp-repeat"));
    runtime.bind_udp(src, uid.clone()).expect("first bind");
    let route = runtime.fabric.presence().get(&uid).expect("route");

    for _ in 0..3 {
        runtime.bind_udp(src, uid.clone()).expect("repeat bind");
    }
    assert_eq!(runtime.fabric.presence().get(&uid), Some(route));
    assert_eq!(runtime.fabric.connection_count(), 1);

    let other = Uid(Bytes::from_static(b"udp-other"));
    runtime
        .bind_udp(src, other.clone())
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
    runtime.bind_udp(src, uid.clone()).expect("UDP bind");
    let udp_route = runtime.fabric.presence().get(&uid).expect("UDP route");

    let (stream, _receiver) = new_connection(&runtime);
    stream.bind(uid.clone()).expect("stream login preempts UDP");
    assert_eq!(runtime.fabric.connection_count(), 2);

    runtime.touch_udp(src);
    assert!(runtime.udp_bindings.is_empty());
    assert_eq!(runtime.fabric.connection_count(), 1);
    assert!(runtime.render_metrics().contains("kxed_connections 1"));

    runtime.bind_udp(src, uid.clone()).expect("UDP login again");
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
