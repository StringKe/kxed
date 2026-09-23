//! HRW 与 Pinned 共用 blake3 哈希内核，但服务不同的重建假设：
//! Resident 可以从业务存储重建，加入节点触发的再平衡是正确行为，用 HRW；
//! plugin 持有的会话状态不可重建，加入节点必须零扰动，用 Pinned。两者互不复用彼此的函数。

use crate::task_gate::TaskAdmissionGates;
use crate::types::{NodeCapabilities, NodeId};

const KEY_DIGEST_CONTEXT: &str = "kxed.placement.key.v1";
const PIN_TAG_CONTEXT: &str = "kxed.placement.pin.v1";
const PROJECTION_CONTEXT: &str = "kxed.placement.view.v1";

/// 参与放置视图一致性摘要的单个成员事实。只收会改变任何候选集的字段，
/// `queue_depth`/`conn_count` 这类每 tick 变化的负载值不参与，否则集群永远达不成一致。
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct MemberFacts {
    pub node: NodeId,
    pub generation: u64,
    pub accepting: bool,
    pub task_gates: TaskAdmissionGates,
    pub capabilities: NodeCapabilities,
    pub resident_hosting: bool,
}

/// 一个进程「眼中的集群」的确定性指纹：先按 NodeId 排序再哈希，只依赖成员事实集合本身。
/// 每个进程把它作为 gossip kv 发布；两个进程发布相同指纹，就意味着它们会对任何 key 算出相同的 HRW 赢家。
pub fn projection_digest(members: &[MemberFacts]) -> u64 {
    let mut sorted = members.to_vec();
    sorted.sort_unstable_by_key(|facts| facts.node);
    let mut hasher = blake3::Hasher::new_derive_key(PROJECTION_CONTEXT);
    for facts in &sorted {
        hasher.update(&facts.node.0.to_be_bytes());
        hasher.update(&facts.generation.to_be_bytes());
        hasher.update(&[u8::from(facts.accepting), facts.task_gates.bits()]);
        hasher.update(&facts.capabilities.bits().to_be_bytes());
        hasher.update(&[u8::from(facts.resident_hosting)]);
    }
    u64::from_be_bytes(
        hasher.finalize().as_bytes()[..8]
            .try_into()
            .expect("blake3 输出至少 8 字节"),
    )
}

/// 把 `(namespace, id)` 派生成 16 字节 key，长度前缀防止跨字段拼接歧义
/// （否则 `("ab", "cd")` 与 `("a", "bcd")` 会撞到同一段字节流）。
pub fn key_digest(namespace: &str, id: &str) -> [u8; 16] {
    let mut hasher = blake3::Hasher::new_derive_key(KEY_DIGEST_CONTEXT);
    hasher.update(&(namespace.len() as u32).to_be_bytes());
    hasher.update(namespace.as_bytes());
    hasher.update(&(id.len() as u32).to_be_bytes());
    hasher.update(id.as_bytes());
    let mut out = [0u8; 16];
    out.copy_from_slice(&hasher.finalize().as_bytes()[..16]);
    out
}

/// 候选集的确定性指纹：先排序再哈希，因此只依赖集合本身，与调用方传入的顺序无关。
/// `generation` 参与摘要——同一 `NodeId` 原地重启会换代，必须让读者据此重新验证
/// HRW 归属；但 `hrw_winner` 不接受 generation，重启不会重排与该节点无关的 key。
pub fn view_digest(entries: &[(NodeId, u64)]) -> u64 {
    let mut sorted = entries.to_vec();
    sorted.sort_unstable_by_key(|(node, _)| *node);
    let mut hasher = blake3::Hasher::new();
    for (node, generation) in &sorted {
        hasher.update(&node.0.to_be_bytes());
        hasher.update(&generation.to_be_bytes());
    }
    u64::from_be_bytes(
        hasher.finalize().as_bytes()[..8]
            .try_into()
            .expect("blake3 输出至少 8 字节"),
    )
}

/// Rendezvous/HRW：对每个候选节点打分，最高分获胜；加入一个节点只会把约
/// `1/N` 的 key 从旧胜者手里抢走，其余 key 的胜者不变，这是「可重建才用 HRW」的前提。
pub fn hrw_winner(key: [u8; 16], candidates: &[NodeId]) -> Option<NodeId> {
    let mut best: Option<(NodeId, u64)> = None;
    for &node in candidates {
        let candidate = (node, hrw_score(key, node));
        if best.is_none_or(|current| better(candidate, current)) {
            best = Some(candidate);
        }
    }
    best.map(|(node, _)| node)
}

fn hrw_score(key: [u8; 16], node: NodeId) -> u64 {
    let mut hasher = blake3::Hasher::new();
    hasher.update(&key);
    hasher.update(&node.0.to_be_bytes());
    u64::from_be_bytes(
        hasher.finalize().as_bytes()[..8]
            .try_into()
            .expect("blake3 输出至少 8 字节"),
    )
}

/// 分数相同时取 NodeId 较小者，由 `NodeId` 的 `derive(Ord)` 提供的全序保证
/// 全部节点算出同一个胜者，不依赖节点观察候选集的顺序。
fn better(candidate: (NodeId, u64), current: (NodeId, u64)) -> bool {
    candidate.1 > current.1 || (candidate.1 == current.1 && candidate.0 < current.0)
}

/// 把一个 incarnation（node + generation）压成定长 8 字节 tag，写进不可重建的
/// page token；<=32 个同时存活 incarnation 对 64 位摘要的生日碰撞概率
/// 约 `32^2 / 2^65 ~= 2.8e-17`，可忽略不计，不需要加宽。
pub fn pinned_tag(node: NodeId, generation: u64) -> [u8; 8] {
    let mut hasher = blake3::Hasher::new_derive_key(PIN_TAG_CONTEXT);
    hasher.update(&node.0.to_be_bytes());
    hasher.update(&generation.to_be_bytes());
    let mut out = [0u8; 8];
    out.copy_from_slice(&hasher.finalize().as_bytes()[..8]);
    out
}

/// 在当前存活集合里按 tag 精确匹配 incarnation。只有该 incarnation 本身消失
/// （节点离开集群或原地重启换代）才会失配，其余成员加入或离开都不影响结果——
/// 这正是 Pinned 相对 HRW 「加入零重排」的来源：它从不重新打分，只做精确查找。
pub fn pinned_resolve(tag: [u8; 8], live: &[(NodeId, u64)]) -> Option<NodeId> {
    live.iter()
        .find(|&&(node, generation)| pinned_tag(node, generation) == tag)
        .map(|&(node, _)| node)
}

#[cfg(test)]
mod tests;
