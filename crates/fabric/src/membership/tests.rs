use super::*;
use std::net::{Ipv4Addr, SocketAddrV4};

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

/// 锁死 gossip kv 的纯增量兼容性：旧版本进程不发 resident_hosting 时，
/// 整条 peer 必须仍然解析成功（而不是像 capabilities/task_gates 缺失那样被 `?` 丢弃）。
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
