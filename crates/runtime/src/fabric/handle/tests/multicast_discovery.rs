use super::*;
use crate::fabric::config::FabricDiscoveryMode;
use std::net::{IpAddr, Ipv4Addr, SocketAddr};

fn unused_multicast_port() -> u16 {
    let listener = std::net::UdpSocket::bind((Ipv4Addr::LOCALHOST, 0)).expect("ephemeral udp");
    listener.local_addr().expect("local addr").port()
}

#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn multicast_discovery_joins_seedless_peers_in_the_same_cluster() {
    let port = unused_multicast_port();
    let multicast_addr = SocketAddr::new(IpAddr::V4(Ipv4Addr::new(239, 255, 77, 99)), port);
    let cluster_id = format!("kxed-mcast-test-{}", std::process::id());

    let make = |node: u128| {
        let mut settings = FabricSettings::with_ephemeral_ports().expect("ephemeral");
        settings.node_id = NodeId(node);
        settings.cluster_id = cluster_id.clone();
        settings.discovery_mode = FabricDiscoveryMode::Multicast;
        settings.multicast_addr = multicast_addr;
        settings.placement_quorum = 2;
        settings.detector.gossip_interval = Duration::from_millis(100);
        settings
    };

    let first = FabricHandle::boot(make(1), Arc::new(EchoHandler))
        .await
        .expect("boot first");
    let second = FabricHandle::boot(make(2), Arc::new(EchoHandler))
        .await
        .expect("boot second");

    let deadline = tokio::time::Instant::now() + kxed_core::testing::EVENT_LIMIT;
    while first.session_count() < 1 || second.session_count() < 1 {
        assert!(
            tokio::time::Instant::now() < deadline,
            "multicast peers must discover each other without explicit seeds"
        );
        tokio::time::sleep(Duration::from_millis(25)).await;
    }

    first.shutdown().await;
    second.shutdown().await;
}
