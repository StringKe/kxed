use super::peer::Peer;
use super::proxy::{Mode, Proxy};
use super::{owns, wait_for};
use bytes::Bytes;
use kxed_core::testing::geometric_midpoint;
use kxed_runtime::fabric::{AckError, Dest, FabricSettings, KIND_PRESENCE_SYNC, NodeId, Uid};
use kxed_runtime::presence::ClientFrame;
use std::time::{Duration, Instant};
use tokio::sync::mpsc;

async fn disconnected_shutdown(in_flight: bool, recover_within_window: bool, frozen: bool) {
    let reserved = std::net::TcpListener::bind("127.0.0.1:0").unwrap();
    let target = reserved.local_addr().unwrap();
    let mut proxy = Proxy::start(target).await;
    let mut config = FabricSettings::with_isolated_ephemeral_ports().unwrap();
    config.node_id = NodeId(2);
    config.cluster_bind = target;
    config.cluster_advertise = proxy.address;
    config.placement_quorum = 2;
    drop(reserved);
    let healthy = Peer::with_config(config).await;
    let mut config = FabricSettings::with_isolated_ephemeral_ports().unwrap();
    config.node_id = NodeId(1);
    config.placement_quorum = 2;
    config.seeds = vec![healthy.fabric.gossip_advertise().unwrap().to_string()];
    let source = Peer::with_config(config).await;
    let peers = [&source, &healthy];
    wait_for(|| {
        peers
            .iter()
            .all(|peer| peer.fabric.live_nodes().len() == 2 && peer.fabric.session_count() == 1)
    })
    .await;

    let uid = Uid(Bytes::from_static(b"healthy-connection-across-tcp-loss"));
    let (sender, mut receiver) = mpsc::channel::<ClientFrame>(2);
    healthy
        .presence
        .bind_user(uid.clone(), healthy.presence.conns.alloc(), sender)
        .unwrap();
    wait_for(|| peers.iter().all(|peer| owns(peer, &uid, NodeId(2)))).await;
    let (sender, mut source_receiver) = mpsc::channel::<ClientFrame>(2);
    source
        .presence
        .bind_user(uid.clone(), source.presence.conns.alloc(), sender)
        .unwrap();
    wait_for(|| peers.iter().all(|peer| owns(peer, &uid, NodeId(1)))).await;
    let before = ClientFrame::Bytes(Bytes::from_static(b"before tcp loss"));
    healthy
        .presence
        .push_bytes(&uid, before.encode().unwrap())
        .await
        .unwrap();
    assert_eq!(
        tokio::time::timeout(kxed_core::testing::EVENT_LIMIT, source_receiver.recv())
            .await
            .unwrap(),
        Some(before)
    );

    proxy
        .set(if in_flight { Mode::Hold } else { Mode::Down })
        .await;
    if !in_flight {
        wait_for(|| source.fabric.session_count() == 0).await;
        assert_eq!(
            source
                .fabric
                .tell_acked(
                    Dest::Node(NodeId(2)),
                    KIND_PRESENCE_SYNC,
                    Bytes::new(),
                    Duration::from_secs(1)
                )
                .await,
            Err(AckError::PeerDead)
        );
    }
    let window = if recover_within_window {
        Duration::from_secs(3)
    } else {
        Duration::from_millis(200)
    };
    let started = Instant::now();
    let mut shutdown = Box::pin(source.presence.shutdown_for(window));
    if in_flight && !frozen {
        assert!(
            tokio::time::timeout(Duration::from_millis(100), &mut shutdown)
                .await
                .is_err()
        );
        proxy.set(Mode::Down).await;
    }
    let early = tokio::time::timeout(Duration::from_millis(100), &mut shutdown).await;
    let waited = early.is_err();
    let membership_alive = peers.iter().all(|peer| peer.fabric.live_nodes().len() == 2);
    if recover_within_window {
        proxy.set(Mode::Pass).await;
    }
    let result = match early {
        Ok(result) => result,
        Err(_) => shutdown.await,
    };
    let elapsed = started.elapsed();
    let outcome_matches = if recover_within_window {
        result.is_ok()
    } else {
        // 断线的对端到期时既没应答也没宣告离开，这一轮放弃它、不算失败，但 drain 不标记完成，旧路由仍留在对端。
        let stale = owns(&healthy, &uid, NodeId(1));
        assert!(
            source
                .presence
                .render_metrics()
                .lines()
                .any(|line| line == "kxed_presence_final_snapshot_abandon_total 1")
        );
        proxy.set(Mode::Pass).await;
        let retry = source.presence.shutdown_for(Duration::from_secs(3)).await;
        // 慢侧指不守窗口、一直挂到对端恢复，最长按 EVENT_LIMIT 计。
        let honored = elapsed < geometric_midpoint(window, kxed_core::testing::EVENT_LIMIT);
        result.is_ok() && stale && elapsed >= window && honored && retry.is_ok()
    };
    wait_for(|| peers.iter().all(|peer| peer.fabric.session_count() == 1)).await;
    let converged = tokio::time::timeout(kxed_core::testing::EVENT_LIMIT, async {
        while owns(&healthy, &uid, NodeId(1)) {
            tokio::time::sleep(Duration::from_millis(5)).await;
        }
    })
    .await;
    let frame = ClientFrame::Bytes(Bytes::from_static(b"after tcp recovery"));
    let push = healthy
        .presence
        .push_bytes(&uid, frame.encode().unwrap())
        .await;
    let delivered = tokio::time::timeout(Duration::from_millis(200), receiver.recv()).await;
    for peer in peers {
        peer.presence.shutdown().await.unwrap();
    }
    for peer in peers {
        peer.fabric.shutdown().await;
    }
    proxy.shutdown().await;
    assert!(membership_alive, "TCP loss was masked by membership death");
    assert!(
        waited && outcome_matches && converged.is_ok(),
        "in_flight={in_flight}, recover_within_window={recover_within_window}, waited={waited}, shutdown={result:?}, elapsed={elapsed:?}, converged={converged:?}, push={push:?}, delivered={delivered:?}"
    );
    assert!(push.is_ok());
    assert_eq!(delivered.unwrap(), Some(frame));
}

#[tokio::test(flavor = "multi_thread", worker_threads = 4)]
async fn missing_tcp_session_does_not_complete_cleanup_on_a_live_member() {
    disconnected_shutdown(false, true, false).await;
}

#[tokio::test(flavor = "multi_thread", worker_threads = 4)]
async fn interrupted_ack_does_not_complete_cleanup_on_a_live_member() {
    disconnected_shutdown(true, true, false).await;
}

/// 窗口用完时放弃断线的对端、shutdown 返回 Ok，连接恢复后再次 shutdown 补发最终 Empty，对端去掉旧路由。
#[tokio::test(flavor = "multi_thread", worker_threads = 4)]
async fn a_disconnected_member_exhausts_the_window_and_cleanup_can_be_retried() {
    disconnected_shutdown(false, false, false).await;
}

#[tokio::test(flavor = "multi_thread", worker_threads = 4)]
async fn an_unanswered_final_snapshot_ack_times_out_without_failing_the_shutdown() {
    disconnected_shutdown(true, false, true).await;
}
