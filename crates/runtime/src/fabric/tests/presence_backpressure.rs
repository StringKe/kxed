use super::*;

#[tokio::test]
async fn presence_count_is_global_routing_state() {
    let h = FabricHandle::local_only(CountingHandler::new()).await;
    h.presence()
        .put(
            crate::fabric::Uid(Bytes::from_static(b"a")),
            NodeId(1),
            1,
            1,
        )
        .unwrap();
    h.presence()
        .put(
            crate::fabric::Uid(Bytes::from_static(b"b")),
            NodeId(2),
            1,
            1,
        )
        .unwrap();
    assert_eq!(h.presence().len(), 2);
    h.presence().evict_node(NodeId(1));
    assert_eq!(h.presence().len(), 1);
    assert!(h.render_metrics().contains("kxed_presence_uids 1"));
    h.shutdown().await;
}

#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn b4_busy_immediate() {
    let (a, b) = tcp_pair(CountingHandler::new(), CountingHandler::new())
        .await
        .unwrap();
    let peer = b.local_id();
    a.pause_peer(peer, true);
    b.pause_all_peers(true);
    let mut busy = false;
    let start = std::time::Instant::now();
    for _ in 0..400 {
        match a.tell(Dest::Node(peer), 40, small()) {
            Ok(()) => {}
            Err(Reject::Busy) => {
                busy = true;
                break;
            }
            Err(e) => panic!("{e:?}"),
        }
    }
    let us = start.elapsed().as_micros();
    assert!(busy, "expected Busy");
    assert!(us < 50_000, "Busy took {us} us");
    a.shutdown().await;
    b.shutdown().await;
}
