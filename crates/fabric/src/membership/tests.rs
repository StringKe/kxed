use super::auth::{seal, GossipAuth};
use super::*;
use kxed_core::SecretString;
use std::net::{Ipv4Addr, SocketAddrV4};

const CLUSTER: &str = "kxed";

fn plain_auth() -> GossipAuth<'static> {
    GossipAuth {
        key: None,
        cluster_id: CLUSTER,
    }
}

fn base_state() -> (ChitchatId, NodeState) {
    let addr = SocketAddr::V4(SocketAddrV4::new(Ipv4Addr::LOCALHOST, 7000));
    let id = ChitchatId::new(NodeId(7).hex(), 1, addr);
    let mut state = NodeState::for_test();
    state.set("fabric_addr", addr.to_string());
    state.set(
        "capabilities",
        capability_gossip_value(NodeCapabilities::TASK_EXECUTION),
    );
    state.set(
        "task_gates",
        task_gate_gossip_value(TaskAdmissionGates::OPEN),
    );
    state.set("accepting", "true");
    (id, state)
}

fn sealed_state(key: &AuthKey) -> (ChitchatId, NodeState) {
    let addr = SocketAddr::V4(SocketAddrV4::new(Ipv4Addr::LOCALHOST, 7000));
    let id = ChitchatId::new(NodeId(7).hex(), 1, addr);
    let mut state = NodeState::for_test();
    for (kv_key, value) in [
        ("fabric_addr", addr.to_string()),
        (
            "capabilities",
            capability_gossip_value(NodeCapabilities::TASK_EXECUTION),
        ),
        (
            "task_gates",
            task_gate_gossip_value(TaskAdmissionGates::OPEN),
        ),
        ("accepting", "true".to_string()),
    ] {
        state.set(kv_key, seal(Some(key), CLUSTER, &id, kv_key, &value));
    }
    (id, state)
}

/// 锁死 gossip kv 的纯增量兼容性：旧版本进程不发 resident_hosting 时，
/// 整条 peer 必须仍然解析成功（而不是像 capabilities/task_gates 缺失那样被 `?` 丢弃）。
#[test]
fn missing_resident_hosting_kv_defaults_false_without_dropping_peer() {
    let (id, state) = base_state();
    let peer = parse_live_peer(plain_auth(), &id, &state)
        .expect("peer parses without resident_hosting kv");
    assert!(!peer.resident_hosting);
}

#[test]
fn resident_hosting_kv_true_is_read_through() {
    let (id, mut state) = base_state();
    state.set("resident_hosting", "true");
    let peer =
        parse_live_peer(plain_auth(), &id, &state).expect("peer parses with resident_hosting kv");
    assert!(peer.resident_hosting);
}

/// 旧版本进程不发 work_intake：缺失必须读成仍接纳新工作，只有显式 false 才退出执行候选。
#[test]
fn work_intake_kv_defaults_open_and_reads_an_explicit_false() {
    let (id, mut state) = base_state();
    let peer = parse_live_peer(plain_auth(), &id, &state).expect("peer parses without the kv");
    assert!(peer.work_intake);
    state.set("work_intake", "false");
    let peer = parse_live_peer(plain_auth(), &id, &state).expect("peer parses with the kv");
    assert!(!peer.work_intake);
}

/// 配了 PSK 时未认证的 gossip 成员一条都进不来：伪造成员既进不了投影，
/// 也不参与 32 节点上限统计。
#[test]
fn unauthenticated_gossip_members_are_dropped_when_a_psk_is_configured() {
    let key = AuthKey::from_secret(&SecretString::from("gossip-shared-secret-1234"));
    let auth = GossipAuth {
        key: Some(&key),
        cluster_id: CLUSTER,
    };
    let (id, forged) = base_state();
    assert!(parse_live_peer(auth, &id, &forged).is_none());

    let (id, sealed) = sealed_state(&key);
    let peer = parse_live_peer(auth, &id, &sealed).expect("sealed peer parses");
    assert_eq!(peer.id, NodeId(7));
    assert!(peer.accepting);
}

/// 别的 PSK 签出来的 kv 不成立，防止「知道 cluster_id 就能伪造成员」。
#[test]
fn gossip_members_sealed_with_another_psk_are_dropped() {
    let key = AuthKey::from_secret(&SecretString::from("gossip-shared-secret-1234"));
    let other = AuthKey::from_secret(&SecretString::from("another-shared-secret-99"));
    let (id, sealed) = sealed_state(&other);
    let auth = GossipAuth {
        key: Some(&key),
        cluster_id: CLUSTER,
    };
    assert!(parse_live_peer(auth, &id, &sealed).is_none());
}
