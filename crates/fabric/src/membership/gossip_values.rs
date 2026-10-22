//! gossip kv 的文本编解码：定长十六进制，解析失败一律 `None`，由调用方决定
//! 是丢弃整条 peer 还是退回默认值。

use super::LivePeer;
use crate::types::{NodeId, ProcessCapabilities, MAX_NODES};
use crate::TaskAdmissionGates;
use chitchat::{ChitchatId, NodeState};
use std::net::SocketAddr;
use std::str::FromStr;

/// gossip kv 的键名与值格式同属 wire，改动必须抬升 `HELLO_VERSION`，见 `tests/wire_golden/`。
pub(crate) mod key {
    pub(crate) const FABRIC_ADDR: &str = "fabric_addr";
    pub(crate) const CAPABILITIES: &str = "capabilities";
    pub(crate) const QUEUE_DEPTH: &str = "queue_depth";
    pub(crate) const CONN_COUNT: &str = "conn_count";
    pub(crate) const ACCEPTING: &str = "accepting";
    pub(crate) const TASK_GATES: &str = "task_gates";
    pub(crate) const RESIDENT_HOSTING: &str = "resident_hosting";
    pub(crate) const WORK_INTAKE: &str = "work_intake";
    pub(crate) const PLACEMENT_VIEW: &str = "placement_view";
    pub(crate) const PLACEMENT_SILENT: &str = "placement_silent";
    pub(crate) const CLUSTER_CONSISTENT: &str = "cluster_consistent";
}

/// gossip 值必须是裸定长小写十六进制，同一状态在线上只有一种文本表示。
/// `const_hex` 本身接受大小写混合并剥掉 `0x` 前缀，所以大小写和长度都要前置卡死。
fn decode_lower_hex<const N: usize>(value: &str) -> Option<[u8; N]> {
    let bare_lower = value.len() == N * 2 && !value.bytes().any(|byte| byte.is_ascii_uppercase());
    bare_lower
        .then(|| const_hex::decode_to_array::<_, N>(value).ok())
        .flatten()
}

pub(crate) fn placement_view_gossip_value(digest: u64) -> String {
    const_hex::encode(digest.to_be_bytes())
}

pub(crate) fn parse_placement_view(value: &str) -> Option<u64> {
    decode_lower_hex::<8>(value).map(u64::from_be_bytes)
}

/// 集群一致键摘要与放置视图指纹同一编码。
pub(crate) fn cluster_consistent_gossip_value(digest: u64) -> String {
    placement_view_gossip_value(digest)
}

pub(crate) fn placement_silent_gossip_value(nodes: &[NodeId]) -> String {
    nodes
        .iter()
        .map(|node| node.hex())
        .collect::<Vec<_>>()
        .join(",")
}

/// 空串是「没有报告」。必须严格升序且不超过 `MAX_NODES` 项：同一报告者不能把一个成员数两次。
pub(crate) fn parse_placement_silent(value: &str) -> Option<Vec<NodeId>> {
    let mut nodes = Vec::new();
    if value.is_empty() {
        return Some(nodes);
    }
    for part in value.split(',') {
        let node = parse_hex_node(part)?;
        if nodes.len() == MAX_NODES || nodes.last().is_some_and(|last| *last >= node) {
            return None;
        }
        nodes.push(node);
    }
    Some(nodes)
}

pub(crate) fn capability_gossip_value(capabilities: ProcessCapabilities) -> String {
    format!("{:06x}", capabilities.bits())
}

pub(crate) fn parse_capabilities(value: &str) -> Option<ProcessCapabilities> {
    let [high, mid, low] = decode_lower_hex::<3>(value)?;
    ProcessCapabilities::from_bits(u32::from_be_bytes([0, high, mid, low]))
}

pub(crate) fn task_gate_gossip_value(gates: TaskAdmissionGates) -> String {
    const_hex::encode(gates.bits().to_be_bytes())
}

pub(crate) fn parse_task_gates(value: &str) -> Option<TaskAdmissionGates> {
    TaskAdmissionGates::from_bits(decode_lower_hex::<1>(value)?[0])
}

fn fabric_addr(state: &NodeState) -> Option<SocketAddr> {
    state
        .get(key::FABRIC_ADDR)
        .and_then(|value| SocketAddr::from_str(value).ok())
        .filter(|addr| !addr.ip().is_unspecified() && !addr.ip().is_multicast())
}

/// chitchat 的额外存活判据：没有可达 fabric 地址的成员不进 live 集合。
pub(crate) fn gossip_liveness(state: &NodeState) -> bool {
    fabric_addr(state).is_some()
}

pub(crate) fn parse_live_peer(id: &ChitchatId, state: &NodeState) -> Option<LivePeer> {
    let node = parse_hex_node(&id.node_id)?;
    let read = |key: &'static str| state.get(key);
    let fabric_addr = fabric_addr(state)?;
    let capabilities = read(key::CAPABILITIES).and_then(parse_capabilities)?;
    let task_gates = read(key::TASK_GATES).and_then(parse_task_gates)?;
    Some(LivePeer {
        id: node,
        generation: id.generation_id,
        gossip_addr: id.gossip_advertise_addr,
        fabric_addr,
        capabilities,
        accepting: read(key::ACCEPTING) == Some("true"),
        task_gates,
        queue_depth: read(key::QUEUE_DEPTH)
            .and_then(|value| value.parse().ok())
            .unwrap_or(0),
        conn_count: read(key::CONN_COUNT)
            .and_then(|value| value.parse().ok())
            .unwrap_or(0),
        resident_hosting: read(key::RESIDENT_HOSTING) == Some("true"),
        work_intake: read(key::WORK_INTAKE) != Some("false"),
        placement_view: read(key::PLACEMENT_VIEW).and_then(parse_placement_view),
        placement_silent: read(key::PLACEMENT_SILENT)
            .and_then(parse_placement_silent)
            .unwrap_or_default(),
        cluster_consistent: read(key::CLUSTER_CONSISTENT).and_then(parse_placement_view),
    })
}

fn parse_hex_node(value: &str) -> Option<NodeId> {
    decode_lower_hex::<16>(value).map(|bytes| NodeId(u128::from_be_bytes(bytes)))
}

#[cfg(test)]
mod tests {
    use super::*;

    /// `NodeId::from_hex` 是宽松的 32 位十六进制读入口，大小写都收；gossip 值
    /// 另外要求小写。两者都不接受 `0x` 前缀，否则同一状态会有两种线上文本。
    #[test]
    fn hex_inputs_stay_bare_and_fixed_length() {
        let node = NodeId(0x0123_4567_89ab_cdef_0123_4567_89ab_cdef);
        assert_eq!(parse_hex_node(&node.hex()), Some(node));
        assert_eq!(NodeId::from_hex(&node.hex().to_uppercase()), Some(node));
        assert_eq!(parse_hex_node(&node.hex().to_uppercase()), None);
        for prefixed in [
            "0x0123456789abcdef0123456789abcdef",
            "0X0123456789abcdef0123456789abcdef",
        ] {
            assert_eq!(NodeId::from_hex(prefixed), None, "{prefixed}");
            assert_eq!(parse_hex_node(prefixed), None, "{prefixed}");
        }
        assert_eq!(
            parse_placement_view(&placement_view_gossip_value(9)),
            Some(9)
        );
        assert_eq!(parse_placement_view("0x00000000000009"), None);
        assert_eq!(
            parse_task_gates(&task_gate_gossip_value(TaskAdmissionGates::CLOSED)),
            Some(TaskAdmissionGates::CLOSED)
        );
        assert_eq!(parse_task_gates("0x0"), None);
        assert_eq!(parse_capabilities("0x0005"), None);
    }

    /// fuzz 发现：chitchat 0.13 按首字节切 key 触发监听器，多字节字符开头的 key 会 panic，见 third_party/chitchat。
    #[test]
    fn a_gossip_key_that_starts_with_a_multibyte_character_is_stored() {
        let mut state = NodeState::for_test();
        state.set("ёkey", "value");
        assert_eq!(state.get("ёkey"), Some("value"));
    }

    #[test]
    fn silent_reports_round_trip_and_reject_non_canonical_lists() {
        let nodes = [NodeId(3), NodeId(0xab)];
        let text = placement_silent_gossip_value(&nodes);
        assert_eq!(parse_placement_silent(&text), Some(nodes.to_vec()));
        assert_eq!(parse_placement_silent(""), Some(Vec::new()));
        let reversed = placement_silent_gossip_value(&[NodeId(0xab), NodeId(3)]);
        let repeated = placement_silent_gossip_value(&[NodeId(3), NodeId(3)]);
        let oversized: Vec<NodeId> = (1..=MAX_NODES as u128 + 1).map(NodeId).collect();
        for invalid in [
            reversed.as_str(),
            repeated.as_str(),
            &placement_silent_gossip_value(&oversized),
            &format!("{text},"),
            &text.to_uppercase(),
        ] {
            assert_eq!(parse_placement_silent(invalid), None, "{invalid}");
        }
    }
}
