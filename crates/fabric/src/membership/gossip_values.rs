//! gossip kv 的文本编解码：定长十六进制，解析失败一律 `None`，由调用方决定
//! 是丢弃整条 peer 还是退回默认值。

use super::LivePeer;
use crate::types::{NodeCapabilities, NodeId};
use crate::TaskAdmissionGates;
use chitchat::{ChitchatId, NodeState};
use std::net::SocketAddr;
use std::str::FromStr;

fn is_lower_hex(value: &str) -> bool {
    value
        .bytes()
        .all(|byte| byte.is_ascii_digit() || (b'a'..=b'f').contains(&byte))
}

pub(crate) fn placement_view_gossip_value(digest: u64) -> String {
    format!("{digest:016x}")
}

pub(crate) fn parse_placement_view(value: &str) -> Option<u64> {
    if value.len() != 16 || !is_lower_hex(value) {
        return None;
    }
    u64::from_str_radix(value, 16).ok()
}

pub(crate) fn capability_gossip_value(capabilities: NodeCapabilities) -> String {
    format!("{:06x}", capabilities.bits())
}

pub(crate) fn parse_capabilities(value: &str) -> Option<NodeCapabilities> {
    if value.len() != 6 || !is_lower_hex(value) {
        return None;
    }
    NodeCapabilities::from_bits(u32::from_str_radix(value, 16).ok()?)
}

pub(crate) fn task_gate_gossip_value(gates: TaskAdmissionGates) -> String {
    format!("{:02x}", gates.bits())
}

pub(crate) fn parse_task_gates(value: &str) -> Option<TaskAdmissionGates> {
    if value.len() != 2 || !is_lower_hex(value) {
        return None;
    }
    TaskAdmissionGates::from_bits(u8::from_str_radix(value, 16).ok()?)
}

pub(super) fn parse_live_peer(
    auth: super::auth::GossipAuth<'_>,
    id: &ChitchatId,
    state: &NodeState,
) -> Option<LivePeer> {
    let node = parse_hex_node(&id.node_id)?;
    let read = |key: &'static str| auth.open(id, key, state.get(key));
    let fabric_addr = read("fabric_addr")
        .and_then(|value| SocketAddr::from_str(value).ok())
        .filter(|addr| !addr.ip().is_unspecified() && !addr.ip().is_multicast())?;
    let capabilities = read("capabilities").and_then(parse_capabilities)?;
    let task_gates = read("task_gates").and_then(parse_task_gates)?;
    Some(LivePeer {
        id: node,
        generation: id.generation_id,
        gossip_addr: id.gossip_advertise_addr,
        fabric_addr,
        capabilities,
        accepting: read("accepting") == Some("true"),
        task_gates,
        queue_depth: read("queue_depth")
            .and_then(|value| value.parse().ok())
            .unwrap_or(0),
        conn_count: read("conn_count")
            .and_then(|value| value.parse().ok())
            .unwrap_or(0),
        resident_hosting: read("resident_hosting") == Some("true"),
        placement_view: read("placement_view").and_then(parse_placement_view),
    })
}

fn parse_hex_node(value: &str) -> Option<NodeId> {
    (!value.bytes().any(|byte| byte.is_ascii_uppercase()))
        .then(|| NodeId::from_hex(value))
        .flatten()
}
