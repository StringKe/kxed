use super::*;

#[tokio::test(flavor = "multi_thread", worker_threads = 4)]
async fn duration_max_deadline_completes_instead_of_panicking() {
    let source = FabricHandle::local_only(CountingHandler::new()).await;
    let peer_handler = CountingHandler::new();
    let peer = FabricHandle::local_only(peer_handler.clone()).await;
    connect_direct(&source, &peer).await.unwrap();
    update_test_members(
        &source,
        &[live_peer(
            peer.local_id().0,
            peer.local_generation(),
            ProcessCapabilities::ALL,
        )],
    );

    let reply = source
        .ask(Dest::Local, 40, Bytes::from_static(b"echo"), Duration::MAX)
        .await;
    assert_eq!(reply, Ok(Bytes::from_static(b"echo")));

    let remote = source
        .ask(
            Dest::Node(peer.local_id()),
            40,
            Bytes::from_static(b"remote"),
            Duration::MAX,
        )
        .await;
    assert_eq!(remote, Ok(Bytes::from_static(b"remote")));

    let acked = source
        .tell_acked(
            Dest::Node(peer.local_id()),
            40,
            Bytes::from_static(b"acked"),
            Duration::MAX,
        )
        .await;
    assert_eq!(acked, Ok(()));
    wait_for_tells(&peer_handler, 1).await;
    assert_eq!(source.metrics().ask_in_flight.load(Ordering::Relaxed), 0);
    assert_eq!(source.metrics().ack_in_flight.load(Ordering::Relaxed), 0);

    source.shutdown().await;
    peer.shutdown().await;
}
