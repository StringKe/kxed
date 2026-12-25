use super::*;
use crate::fabric::config::FabricSettings;
use chitchat::{
    ChitchatConfig, ChitchatId, FailureDetectorConfig, NodeState, ProtocolVersion, spawn_chitchat,
};
use std::net::{Ipv4Addr, SocketAddrV4};

#[tokio::test(start_paused = true)]
async fn configured_deletion_grace_controls_running_gossip_collection() {
    let config = FabricSettings::from_vars(|key| {
        (key == "DETECTOR_DELETION_GRACE").then(|| "1m".to_owned())
    })
    .unwrap();
    let (membership, _termination) =
        Membership::spawn(&config, config.gossip_bind, true, TaskAdmissionGates::OPEN)
            .await
            .unwrap();
    {
        let mut state = membership.state.lock().await;
        state.self_node_state().set("deleted", "value");
        state.self_node_state().delete("deleted");
        state.self_node_state().set("retained", "value");
    }
    tokio::time::advance(Duration::from_secs(59)).await;
    assert!(
        membership
            .state
            .lock()
            .await
            .self_node_state()
            .get_versioned("deleted")
            .is_some()
    );
    tokio::time::advance(Duration::from_secs(2)).await;
    tokio::time::timeout(kxed_core::testing::EVENT_LIMIT, async {
        loop {
            if membership
                .state
                .lock()
                .await
                .self_node_state()
                .get_versioned("deleted")
                .is_none()
            {
                break;
            }
            tokio::time::sleep(config.detector.gossip_interval).await;
        }
    })
    .await
    .expect("删除标记应按配置回收");
    assert_eq!(
        membership
            .state
            .lock()
            .await
            .self_node_state()
            .get("retained"),
        Some("value")
    );
    membership.shutdown().await.unwrap();
}

fn base_state() -> (ChitchatId, NodeState) {
    let addr = SocketAddr::V4(SocketAddrV4::new(Ipv4Addr::LOCALHOST, 7000));
    let id = ChitchatId::new(NodeId(7).hex(), 1, addr);
    let mut state = NodeState::for_test();
    state.set("fabric_addr", addr.to_string());
    state.set(
        "capabilities",
        capability_gossip_value(ProcessCapabilities::TASK_EXECUTION),
    );
    state.set(
        "task_gates",
        task_gate_gossip_value(TaskAdmissionGates::OPEN),
    );
    state.set("accepting", "true");
    (id, state)
}

/// 校验 gossip kv 的增量兼容性：未发布 `resident_hosting` 时默认按 `false` 解析，不丢弃整条 peer。
#[test]
fn missing_resident_hosting_kv_defaults_false_without_dropping_peer() {
    let (id, state) = base_state();
    let peer = parse_live_peer(&id, &state).expect("peer parses without resident_hosting kv");
    assert!(!peer.resident_hosting);
}

#[test]
fn resident_hosting_kv_true_is_read_through() {
    let (id, mut state) = base_state();
    state.set("resident_hosting", "true");
    let peer = parse_live_peer(&id, &state).expect("peer parses with resident_hosting kv");
    assert!(peer.resident_hosting);
}

/// 未发布 `work_intake` 时默认按接纳新工作处理，仅显式 `"false"` 退出执行候选集。
#[test]
fn work_intake_kv_defaults_open_and_reads_an_explicit_false() {
    let (id, mut state) = base_state();
    let peer = parse_live_peer(&id, &state).expect("peer parses without the kv");
    assert!(peer.work_intake);
    state.set("work_intake", "false");
    let peer = parse_live_peer(&id, &state).expect("peer parses with the kv");
    assert!(!peer.work_intake);
}

/// 没有可达 fabric 地址的成员不进 live 集合，也不参与 32 节点上限统计。
#[test]
fn members_without_a_reachable_fabric_address_are_not_live() {
    let (_, mut state) = base_state();
    assert!(gossip_liveness(&state));
    state.set("fabric_addr", "0.0.0.0:7000");
    assert!(!gossip_liveness(&state));
    state.set("fabric_addr", "not-an-address");
    assert!(!gossip_liveness(&state));
}

/// 当摘要挤占报文使剩余 `delta_mtu` 落入 `0..100`（依次精确触发 `mtu = 50` 与 `mtu = 0`）时，应答方优雅返回空或部分 `SynAck`，绝不因 `DeltaSerializer::with_mtu` 断言 panic。
#[tokio::test]
async fn crowded_digest_leaving_tiny_or_zero_delta_mtu_replies_without_panic() {
    use chitchat::transport::{ChannelTransport, Transport};
    use chitchat::{ChitchatEnvelope, ChitchatMessage, Serializable};

    let cluster = "kxed-tiny-mtu";
    let chan = ChannelTransport::with_mtu(70_000);
    let c_addr: SocketAddr = "127.0.0.1:19001".parse().unwrap();
    let p_addr: SocketAddr = "127.0.0.1:19002".parse().unwrap();
    let config = ChitchatConfig {
        chitchat_id: ChitchatId::new("self".to_owned(), 1, c_addr),
        cluster_id: cluster.to_owned(),
        extra_cluster_ids: Default::default(),
        gossip_interval: Duration::from_secs(60),
        listen_addr: c_addr,
        seed_nodes: Vec::new(),
        failure_detector_config: FailureDetectorConfig::default(),
        marked_for_deletion_grace_period: Duration::from_secs(60),
        catchup_callback: None,
        extra_liveness_predicate: None,
        protocol_version: ProtocolVersion::V0,
    };
    let crowded = spawn_chitchat(config, vec![("k".to_owned(), "v".to_owned())], &chan)
        .await
        .unwrap();
    let mut peer = chan.open(p_addr).await.unwrap();
    crowded
        .with_chitchat(|chitchat| {
            for idx in 0..250u16 {
                let id = ChitchatId::new(
                    format!("p{idx:03}-{}", "x".repeat(215)),
                    1,
                    ([127, 0, 0, 1], 20_000 + idx).into(),
                );
                chitchat.reset_node_state_if_update(&id, std::iter::empty(), 1, 0);
            }
            let mtu50 = ChitchatId::new("m".repeat(55), 1, ([127, 0, 0, 1], 25_000).into());
            chitchat.reset_node_state_if_update(&mtu50, std::iter::empty(), 1, 0);
        })
        .await;
    let make_syn = || {
        let mut raw = Vec::from(45_139u16.to_le_bytes());
        raw.extend_from_slice(&[0, 0, 0, 0]);
        cluster.serialize(&mut raw);
        ChitchatEnvelope::deserialize(&mut &raw[..]).unwrap()
    };
    peer.send(c_addr, make_syn()).await.unwrap();
    let reply_50 = tokio::time::timeout(kxed_core::testing::EVENT_LIMIT, peer.recv())
        .await
        .expect("delta_mtu = 50 replies without panic")
        .unwrap();
    assert!(matches!(
        reply_50.envelope.message,
        ChitchatMessage::SynAck { .. }
    ));

    crowded
        .with_chitchat(|chitchat| {
            let mtu0 = ChitchatId::new("z".repeat(50), 1, ([127, 0, 0, 1], 25_001).into());
            chitchat.reset_node_state_if_update(&mtu0, std::iter::empty(), 1, 0);
        })
        .await;
    peer.send(c_addr, make_syn()).await.unwrap();
    let reply_0 = tokio::time::timeout(kxed_core::testing::EVENT_LIMIT, peer.recv())
        .await
        .expect("delta_mtu = 0 replies without panic")
        .unwrap();
    assert!(matches!(
        reply_0.envelope.message,
        ChitchatMessage::SynAck { .. }
    ));
    crowded.shutdown().await.unwrap();
}

/// 2 MiB 全零压进数 KB 的单帧与多块 zstd 炸弹、超限条目流以及超长 `node_id` / `cluster_id` 均返回解码错误。
#[test]
fn chitchat_wire_decoder_rejects_zstd_bombs_and_oversized_identifiers() {
    use chitchat::{
        ChitchatEnvelope, Deserializable, MAX_CLUSTER_ID_BYTES, MAX_DECOMPRESSED_BYTES,
        MAX_NODE_ID_BYTES, Serializable,
    };

    fn zstd_zero_frame(mut remaining: usize) -> Vec<u8> {
        let mut frame = Vec::from([0x28, 0xb5, 0x2f, 0xfd, 0xa0]);
        frame.extend_from_slice(&(remaining as u32).to_le_bytes());
        loop {
            let chunk = remaining.min(128 * 1024);
            remaining -= chunk;
            let header = ((chunk as u32) << 3) | (1 << 1) | u32::from(remaining == 0);
            frame.extend_from_slice(&header.to_le_bytes()[..3]);
            frame.push(0x00);
            if remaining == 0 {
                return frame;
            }
        }
    }

    let wrap_ack = |chunk: &[u8], count: usize| {
        let mut msg = Vec::from(45_139u16.to_le_bytes());
        msg.extend_from_slice(&[ProtocolVersion::V0.to_code(), 2]);
        for _ in 0..count {
            msg.push(1);
            msg.extend_from_slice(&(chunk.len() as u16).to_le_bytes());
            msg.extend_from_slice(chunk);
        }
        msg.push(0);
        msg
    };
    assert!(ChitchatEnvelope::deserialize(&mut &wrap_ack(&zstd_zero_frame(0), 1)[..]).is_ok());

    let single_bomb = wrap_ack(&zstd_zero_frame(2 * 1024 * 1024), 1);
    assert!(single_bomb.len() < 128);
    assert!(ChitchatEnvelope::deserialize(&mut &single_bomb[..]).is_err());

    let blocks = (2 * 1024 * 1024) / (32 * 1024);
    assert!(blocks * 32 * 1024 > MAX_DECOMPRESSED_BYTES);
    let multi_bomb = wrap_ack(&zstd_zero_frame(32 * 1024), blocks);
    assert!(multi_bomb.len() < 2048);
    let err = ChitchatEnvelope::deserialize(&mut &multi_bomb[..]).unwrap_err();
    assert!(err.to_string().contains("exceeds maximum size"), "{err}");

    let addr: SocketAddr = "127.0.0.1:7000".parse().unwrap();
    let long_node = ChitchatId::new("n".repeat(MAX_NODE_ID_BYTES + 1), 1, addr).serialize_to_vec();
    assert!(ChitchatId::deserialize(&mut &long_node[..]).is_err());

    let mut long_cluster_syn = Vec::from(45_139u16.to_le_bytes());
    long_cluster_syn.extend_from_slice(&[0, 0, 0, 0]);
    "c".repeat(MAX_CLUSTER_ID_BYTES + 1)
        .serialize(&mut long_cluster_syn);
    assert!(ChitchatEnvelope::deserialize(&mut &long_cluster_syn[..]).is_err());
}

#[tokio::test]
async fn static_membership_backend_filters_self_tracks_kvs_and_shuts_down() {
    let local = NodeId(1);
    let peer_addr: SocketAddr = "127.0.0.1:7900".parse().unwrap();
    let backend = StaticMembership::new(
        local,
        [
            StaticPeer::new(local, "127.0.0.1:7899".parse().unwrap()),
            StaticPeer::new(NodeId(2), peer_addr)
                .with_generation(3)
                .with_resident_hosting(true),
        ],
    );

    assert_eq!(backend.name(), "static");
    assert_eq!(backend.local_id(), local);

    let snapshot = backend.live_peers();
    assert_eq!(snapshot.observed_nodes, 2);
    assert!(snapshot.gossip_stats.is_none());
    assert_eq!(snapshot.peers.len(), 1);
    assert_eq!(snapshot.peers[0].id, NodeId(2));
    assert_eq!(snapshot.peers[0].generation, 3);
    assert_eq!(snapshot.peers[0].fabric_addr, peer_addr);
    assert!(snapshot.peers[0].resident_hosting);

    backend.set_kv("accepting", "true").await;
    assert_eq!(backend.local_kv("accepting").as_deref(), Some("true"));

    let hinted: SocketAddr = "127.0.0.1:7905".parse().unwrap();
    backend.hint_peer(hinted).await.unwrap();
    assert_eq!(backend.hinted_peers(), vec![hinted]);

    assert!(backend.remove_peer(NodeId(2)).is_some());
    assert_eq!(backend.live_peers().peers.len(), 0);

    let (res, graceful) = backend
        .shutdown_by(std::time::Instant::now() + Duration::from_secs(1))
        .await;
    assert!(res.is_ok());
    assert!(graceful);
    assert!(backend.hint_peer(hinted).await.is_err());
}
