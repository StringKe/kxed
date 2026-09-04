//! gossip kv 的文本编解码：定长十六进制，解析失败一律 `None`，由调用方决定
//! 是丢弃整条 peer 还是退回默认值。

use super::LivePeer;
use crate::types::{NodeCapabilities, NodeId};
use crate::TaskAdmissionGates;
use chitchat::{ChitchatId, NodeState};
use std::net::SocketAddr;
use std::str::FromStr;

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

pub(crate) fn capability_gossip_value(capabilities: NodeCapabilities) -> String {
    format!("{:06x}", capabilities.bits())
}

pub(crate) fn parse_capabilities(value: &str) -> Option<NodeCapabilities> {
    let [high, mid, low] = decode_lower_hex::<3>(value)?;
    NodeCapabilities::from_bits(u32::from_be_bytes([0, high, mid, low]))
}

pub(crate) fn task_gate_gossip_value(gates: TaskAdmissionGates) -> String {
    const_hex::encode(gates.bits().to_be_bytes())
}

pub(crate) fn parse_task_gates(value: &str) -> Option<TaskAdmissionGates> {
    TaskAdmissionGates::from_bits(decode_lower_hex::<1>(value)?[0])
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
}
