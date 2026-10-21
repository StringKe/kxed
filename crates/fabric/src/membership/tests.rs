use super::*;
use std::net::{Ipv4Addr, SocketAddrV4};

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

/// 旧版本进程不发 work_intake：缺失必须读成仍接纳新工作，只有显式 false 才退出执行候选。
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
