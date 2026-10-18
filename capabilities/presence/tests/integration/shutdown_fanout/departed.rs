use super::peer::{Fault, Peer};
use super::{owns, wait_for};
use bytes::Bytes;
use kxed_core::testing::{geometric_midpoint, UNTESTED_DEADLINE};
use kxed_fabric::{FabricSettings, NodeId, Uid};
use kxed_presence::ClientFrame;
use std::sync::atomic::Ordering;
use std::time::{Duration, Instant};
use tokio::sync::mpsc;

/// 快侧是对端在这段时间后宣告离开或已离开，慢侧是把 `UNTESTED_DEADLINE` 预算耗光。
const DEPARTURE: Duration = Duration::from_millis(100);

fn released_before_the_budget(elapsed: Duration) -> bool {
    elapsed < geometric_midpoint(DEPARTURE, UNTESTED_DEADLINE)
}

fn paired_config(node: u128) -> FabricSettings {
    let mut config = FabricSettings::with_isolated_ephemeral_ports().unwrap();
    config.node_id = NodeId(node);
    config.placement_quorum = 2;
    config
}

async fn connected_pair() -> (Peer, Peer) {
    let leaving = Peer::with_config(paired_config(2)).await;
    let mut config = paired_config(1);
    config.seeds = vec![leaving.fabric.gossip_advertise().unwrap().to_string()];
    let source = Peer::with_config(config).await;
    wait_for(|| {
        [&source, &leaving]
            .iter()
            .all(|peer| peer.fabric.live_nodes().len() == 2 && peer.fabric.session_count() == 1)
    })
    .await;
    (source, leaving)
}

/// 两节点同时停机：对端先关入站再宣告离开，最终 Empty 收到的 Closed 不算失败，等到 Departing 即完成。
#[tokio::test(flavor = "multi_thread", worker_threads = 4)]
async fn a_peer_refusing_with_closed_inbound_completes_the_final_snapshot() {
    let (source, leaving) = connected_pair().await;
    leaving.mailbox.fault(NodeId(1), Fault::Closed);
    let departing = leaving.fabric.clone();
    let departure = tokio::spawn(async move {
        tokio::time::sleep(DEPARTURE).await;
        departing.begin_shutdown();
    });

    let started = Instant::now();
    let result = source.presence.drain_with_timeout(UNTESTED_DEADLINE).await;
    let elapsed = started.elapsed();
    let refused = leaving.mailbox.refused.load(Ordering::Relaxed);

    departure.await.unwrap();
    source.presence.shutdown().await.unwrap();
    for peer in [&source, &leaving] {
        peer.fabric.shutdown().await;
    }
    assert!(refused > 0, "the Closed refusal was not exercised");
    assert!(result.is_ok(), "{result:?}");
    assert!(
        released_before_the_budget(elapsed),
        "the Closed peer consumed the retry budget: {elapsed:?}"
    );
}

#[tokio::test(flavor = "multi_thread", worker_threads = 4)]
async fn a_locally_closed_fabric_still_fails_the_final_snapshot() {
    let (source, leaving) = connected_pair().await;
    source.fabric.begin_shutdown();

    let result = source
        .presence
        .drain_with_timeout(Duration::from_secs(1))
        .await;

    let leaving_drain = leaving.presence.shutdown().await;
    source.fabric.shutdown().await;
    leaving.fabric.shutdown().await;
    assert!(result.is_err(), "{result:?}");
    assert!(leaving_drain.is_ok(), "{leaving_drain:?}");
}

/// 整批 SIGTERM 的形状：先退出的进程还留在后退出者的 membership 里，最终 Empty
/// 因此打向一个已经关掉的 session。它宣告过 Departing，所以那里没有待清理状态。
#[tokio::test(flavor = "multi_thread", worker_threads = 4)]
async fn a_departed_peer_does_not_consume_the_final_snapshot_budget() {
    let leaving = Peer::with_config(paired_config(2)).await;
    let mut config = paired_config(1);
    config.seeds = vec![leaving.fabric.gossip_advertise().unwrap().to_string()];
    let source = Peer::with_config(config).await;
    let peers = [&source, &leaving];
    wait_for(|| {
        peers
            .iter()
            .all(|peer| peer.fabric.live_nodes().len() == 2 && peer.fabric.session_count() == 1)
    })
    .await;

    let uid = Uid(Bytes::from_static(b"connection-owned-by-the-last-node"));
    let (sender, _receiver) = mpsc::channel::<ClientFrame>(2);
    source
        .presence
        .bind_user(uid.clone(), source.presence.conns.alloc(), sender)
        .unwrap();
    wait_for(|| peers.iter().all(|peer| owns(peer, &uid, NodeId(1)))).await;

    leaving.presence.shutdown().await.unwrap();
    leaving.fabric.shutdown().await;
    wait_for(|| source.fabric.has_peer_departed(NodeId(2))).await;
    let membership_alive = source.fabric.live_nodes().len() == 2;

    let started = Instant::now();
    let result = source
        .presence
        .shutdown_with_timeout(UNTESTED_DEADLINE)
        .await;
    let elapsed = started.elapsed();
    source.fabric.shutdown().await;
    assert!(
        membership_alive,
        "membership judged the departed peer dead before the snapshot was attempted"
    );
    assert!(result.is_ok(), "{result:?}");
    assert!(
        released_before_the_budget(elapsed),
        "the departed peer still consumed the retry budget: {elapsed:?}"
    );
}

/// 单核整批退出时先退出者的 Departing 可能没被读到，对端只看到 session 断开；
/// 它此前送达的最终 Empty 已证明这一代不再服务路由，后退出者不能为它耗光重试预算。
#[tokio::test(flavor = "multi_thread", worker_threads = 4)]
async fn a_peer_that_delivered_its_final_snapshot_needs_no_reply_after_its_session_is_lost() {
    let leaving = Peer::with_config(paired_config(2)).await;
    let mut config = paired_config(1);
    config.seeds = vec![leaving.fabric.gossip_advertise().unwrap().to_string()];
    let source = Peer::with_config(config).await;
    let peers = [&source, &leaving];
    wait_for(|| {
        peers
            .iter()
            .all(|peer| peer.fabric.live_nodes().len() == 2 && peer.fabric.session_count() == 1)
    })
    .await;

    let uid = Uid(Bytes::from_static(b"connection-outliving-a-drained-peer"));
    let (sender, _receiver) = mpsc::channel::<ClientFrame>(2);
    source
        .presence
        .bind_user(uid.clone(), source.presence.conns.alloc(), sender)
        .unwrap();
    wait_for(|| peers.iter().all(|peer| owns(peer, &uid, NodeId(1)))).await;

    leaving.presence.shutdown().await.unwrap();
    leaving.fabric.emergency_stop();
    wait_for(|| source.fabric.session_count() == 0).await;
    let departure_unseen = !source.fabric.has_peer_departed(NodeId(2));
    let membership_alive = source.fabric.live_nodes().len() == 2;

    let started = Instant::now();
    let result = source
        .presence
        .shutdown_with_timeout(UNTESTED_DEADLINE)
        .await;
    let elapsed = started.elapsed();
    source.fabric.shutdown().await;
    assert!(
        departure_unseen && membership_alive,
        "the lost-Departing window was not reproduced: departure_unseen={departure_unseen}, membership_alive={membership_alive}"
    );
    assert!(result.is_ok(), "{result:?}");
    assert!(
        released_before_the_budget(elapsed),
        "the drained peer still consumed the retry budget: {elapsed:?}"
    );
}

/// crash 不留 Departing，退出方只能等 membership 判死；判死同时收走 departed 记录，
/// 重试循环必须以「对端已不在视图」结束，而不是把整段 deadline 耗光。
#[tokio::test(flavor = "multi_thread", worker_threads = 4)]
async fn a_crashed_peer_removed_from_membership_ends_the_final_snapshot_retry() {
    let mut config = paired_config(2);
    config.detector.gossip_interval = Duration::from_millis(100);
    let crashed = Peer::with_config(config).await;
    let mut config = paired_config(1);
    config.detector.gossip_interval = Duration::from_millis(100);
    config.seeds = vec![crashed.fabric.gossip_advertise().unwrap().to_string()];
    let source = Peer::with_config(config).await;
    let peers = [&source, &crashed];
    wait_for(|| {
        peers
            .iter()
            .all(|peer| peer.fabric.live_nodes().len() == 2 && peer.fabric.session_count() == 1)
    })
    .await;

    let uid = Uid(Bytes::from_static(b"connection-outliving-a-crashed-peer"));
    let (sender, _receiver) = mpsc::channel::<ClientFrame>(2);
    source
        .presence
        .bind_user(uid.clone(), source.presence.conns.alloc(), sender)
        .unwrap();
    wait_for(|| peers.iter().all(|peer| owns(peer, &uid, NodeId(1)))).await;

    crashed.fabric.emergency_stop();
    wait_for(|| source.fabric.session_count() == 0).await;
    let membership_alive = source.fabric.live_nodes().len() == 2;

    let window = Duration::from_secs(30);
    let started = Instant::now();
    let result = source.presence.shutdown_with_timeout(window).await;
    let elapsed = started.elapsed();
    let membership_removed = source.fabric.live_nodes().len() == 1;
    source.fabric.shutdown().await;
    assert!(
        membership_alive,
        "membership judged the crashed peer dead before the snapshot was attempted"
    );
    assert!(result.is_ok(), "{result:?}");
    assert!(
        membership_removed && elapsed < window / 2,
        "the snapshot retry outlived the membership view: removed={membership_removed}, elapsed={elapsed:?}"
    );
}
