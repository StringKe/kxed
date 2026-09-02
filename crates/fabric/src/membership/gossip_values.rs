//! gossip kv 的文本编解码：定长十六进制，解析失败一律 `None`，由调用方决定
//! 是丢弃整条 peer 还是退回默认值。

use crate::types::NodeCapabilities;
use crate::TaskAdmissionGates;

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
