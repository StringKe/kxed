//! 抢占者不发 Evict 就消失（进程崩溃，或同一 NodeId 以新 generation 重启）时，Fabric 按成员变化删掉它的 route，
//! 旧进程在下一次 reconcile 为仍在线的被抢占连接重新发布本机 route。两种情形都由真实 membership 变化驱动。

/// 删除 route 之后到重新发布之间只隔一个 reconcile 周期（250ms），余量覆盖调度抖动。
const RECLAIM_BOUND: Duration = Duration::from_secs(2);

fn fast_detector(mut config: FabricSettings) -> FabricSettings {
    config.detector.gossip_interval = Duration::from_millis(100);
    config
}

fn peer_config(a_fabric: &FabricHandle, node: NodeId, generation: u64) -> FabricSettings {
    let mut config = fast_detector(FabricSettings::with_isolated_ephemeral_ports().unwrap());
    config.node_id = node;
    config.generation = generation;
    config.seeds = vec![a_fabric.gossip_advertise().unwrap().to_string()];
    config.placement_quorum = 2;
    config
}

async fn wait_for(condition: impl Fn() -> bool, limit: Duration, context: &str) {
    tokio::time::timeout(limit, async {
        while !condition() {
            tokio::time::sleep(Duration::from_millis(10)).await;
        }
    })
    .await
    .expect(context);
}

fn owner_of(fabric: &FabricHandle, uid: &Uid) -> Option<NodeId> {
    fabric.presence().get(uid).map(|entry| entry.node)
}

/// A 先持有 uid，B 随后 bind 抢占 canonical route；单登录关闭，A 的旧连接保持在线。
async fn preempt_from_b(
    a_fabric: &FabricHandle,
    a_presence: &PresenceRuntime,
    b_fabric: &FabricHandle,
    b_presence: &PresenceRuntime,
    uid: &Uid,
) -> mpsc::Receiver<ClientFrame> {
    let (stale_sender, stale_receiver) = mpsc::channel(4);
    a_presence
        .bind_user(uid.clone(), a_presence.conns.alloc(), stale_sender)
        .expect("old owner bind");
    let a_id = a_fabric.local_id();
    wait_for(
        || owner_of(b_fabric, uid) == Some(a_id),
        Duration::from_secs(10),
        "old owner never became canonical on the preemptor",
    )
    .await;
    let (fresh_sender, _fresh_receiver) = mpsc::channel(4);
    b_presence
        .bind_user(uid.clone(), b_presence.conns.alloc(), fresh_sender)
        .expect("preempting bind");
    let b_id = b_fabric.local_id();
    wait_for(
        || owner_of(a_fabric, uid) == Some(b_id),
        Duration::from_secs(10),
        "old owner never accepted the preemption",
    )
    .await;
    assert!(a_presence.conns.has_live(uid));
    stale_receiver
}

/// route 已回到 A 后，从 A 推送必须送达被抢占过的旧连接。
async fn assert_reclaimed(
    a_fabric: &FabricHandle,
    a_presence: &PresenceRuntime,
    uid: &Uid,
    stale_receiver: &mut mpsc::Receiver<ClientFrame>,
) {
    let a_id = a_fabric.local_id();
    wait_for(
        || owner_of(a_fabric, uid) == Some(a_id),
        RECLAIM_BOUND,
        "the preempted connection's route was not republished within one reconcile period",
    )
    .await;
    let pushed = ClientFrame::Bytes(Bytes::from_static(b"after-the-preemptor-vanished"));
    a_presence
        .push_bytes(uid, pushed.encode().unwrap())
        .await
        .expect("push to the remaining connection");
    assert_eq!(
        tokio::time::timeout(EVENT_LIMIT, stale_receiver.recv())
            .await
            .unwrap(),
        Some(pushed)
    );
}

#[tokio::test(flavor = "multi_thread", worker_threads = 4)]
async fn a_preempted_connection_is_reachable_again_after_the_preemptor_crashes() {
    let (a_fabric, a_presence, _) = boot_network_presence(fast_detector(
        FabricSettings::with_isolated_ephemeral_ports().unwrap(),
    ))
    .await;
    let fresh = FabricSettings::with_isolated_ephemeral_ports().unwrap();
    let (b_node, b_generation) = (fresh.node_id, fresh.generation);
    let (b_fabric, b_presence, _) =
        boot_network_presence(peer_config(&a_fabric, b_node, b_generation)).await;
    wait_pair_ready(&a_fabric, &b_fabric).await;
    let uid = Uid(Bytes::from_static(b"preemptor-crashed"));
    let mut stale_receiver =
        preempt_from_b(&a_fabric, &a_presence, &b_fabric, &b_presence, &uid).await;

    // emergency_stop 不发 Evict，也不宣告 Departing：A 只能等 membership 判死。
    b_fabric.emergency_stop();
    wait_for(
        || !a_fabric.live_nodes().contains(&b_node),
        Duration::from_secs(30),
        "membership never removed the crashed preemptor",
    )
    .await;
    assert_reclaimed(&a_fabric, &a_presence, &uid, &mut stale_receiver).await;

    a_presence.shutdown().await.unwrap();
    a_fabric.shutdown().await;
    drop(b_presence);
}

#[tokio::test(flavor = "multi_thread", worker_threads = 4)]
async fn a_preempted_connection_is_reachable_again_after_the_preemptor_restarts() {
    let (a_fabric, a_presence, _) = boot_network_presence(fast_detector(
        FabricSettings::with_isolated_ephemeral_ports().unwrap(),
    ))
    .await;
    let fresh = FabricSettings::with_isolated_ephemeral_ports().unwrap();
    let (b_node, old_generation) = (fresh.node_id, fresh.generation);
    let (old_fabric, old_presence, _) =
        boot_network_presence(peer_config(&a_fabric, b_node, old_generation)).await;
    wait_pair_ready(&a_fabric, &old_fabric).await;
    let uid = Uid(Bytes::from_static(b"preemptor-restarted"));
    let mut stale_receiver =
        preempt_from_b(&a_fabric, &a_presence, &old_fabric, &old_presence, &uid).await;

    // 同一 NodeId 以新 generation 重启：旧一代没有机会发 Evict，A 按换代只驱逐旧一代写入的 route。
    old_fabric.emergency_stop();
    let new_generation = old_generation + 1;
    let (new_fabric, new_presence, _) =
        boot_network_presence(peer_config(&a_fabric, b_node, new_generation)).await;
    wait_for(
        || a_fabric.live_node_generation(b_node) == Some(new_generation),
        Duration::from_secs(30),
        "A never observed the preemptor's new generation",
    )
    .await;
    assert_reclaimed(&a_fabric, &a_presence, &uid, &mut stale_receiver).await;

    a_presence.shutdown().await.unwrap();
    new_presence.shutdown().await.unwrap();
    a_fabric.shutdown().await;
    new_fabric.shutdown().await;
    drop(old_presence);
}

use super::*;
